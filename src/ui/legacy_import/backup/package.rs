//! A backup has one work ID and no caller-supplied destination paths.
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const INDEX: &str = "work.json";
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;
const MAX_FILES: usize = 32768;
const FOLDERS: [&str; 4] = ["auto", "timeline", "seen-cg", "favorite-cg"];

pub(super) struct Work {
    pub id: String,
    pub dir: PathBuf,
    pub nodes: HashSet<String>,
    pub after: bool,
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Index {
    version: u32,
    story: String,
    files: usize,
}

fn allowed(name: &str, after: bool) -> bool {
    if matches!(
        name,
        "quick.json"
            | "resume.json"
            | "read-progress.json"
            | "story-progress.json"
            | "heard-music.json"
    ) {
        return true;
    }
    if after && name == "gallery.json" {
        return true;
    }
    if !after && matches!(name, "achievements.json" | "favorites.json") {
        return true;
    }
    if let Some(n) = name
        .strip_prefix("slot-")
        .and_then(|s| s.strip_suffix(".json"))
    {
        return n
            .parse::<usize>()
            .is_ok_and(|v| v > 0 && v.to_string() == n);
    }
    let Some((folder, file)) = name.split_once('/') else {
        return false;
    };
    if file.len() > 100 || file.is_empty() {
        return false;
    }
    match folder {
        "seen-cg" | "favorite-cg" => {
            !after && file.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        }
        "timeline" => file
            .strip_suffix(".json")
            .is_some_and(|s| s.len() == 16 && s.bytes().all(|c| c.is_ascii_hexdigit())),
        "auto" => file
            .strip_prefix("auto-")
            .and_then(|s| s.strip_suffix(".json"))
            .is_some_and(|s| {
                let mut p = s.split('-');
                p.next()
                    .is_some_and(|v| v.len() == 20 && v.parse::<u64>().is_ok())
                    && p.next().is_some_and(|v| v.parse::<usize>().is_ok())
                    && p.next()
                        .is_some_and(|v| v.len() == 16 && v.bytes().all(|c| c.is_ascii_hexdigit()))
                    && p.next().is_none()
            }),
        _ => false,
    }
}

impl Work {
    fn check(&self) -> Result<()> {
        ensure!(
            self.dir.file_name().and_then(|s| s.to_str()) == Some(self.id.as_str())
                && !self.dir.is_symlink(),
            "当前存档目录不匹配"
        );
        Ok(())
    }

    fn check_file(&self, name: &str, bytes: &[u8]) -> Result<()> {
        ensure!(allowed(name, self.after), "备份含有其他作品或未知的文件");
        if !name.ends_with(".json") {
            ensure!(bytes.is_empty(), "CG 记录无效");
            return Ok(());
        }
        if name.starts_with("slot-")
            || name.starts_with("auto/")
            || matches!(name, "quick.json" | "resume.json")
        {
            #[derive(serde::Deserialize)]
            struct Slot {
                version: u32,
                story_id: String,
                node_id: String,
                history: Vec<String>,
            }
            let slot: Slot = serde_json::from_slice(bytes).context("存档数据不完整")?;
            ensure!(
                slot.version == 1
                    && slot.story_id == self.id
                    && self.nodes.contains(&slot.node_id)
                    && slot.history.len() <= 1000
                    && slot.history.iter().all(|s| self.nodes.contains(s)),
                "存档所属作品或剧情位置不匹配"
            );
        } else if name.starts_with("timeline/") {
            #[derive(serde::Deserialize)]
            struct Visit {
                id: u64,
                message: String,
            }
            let v: Visit = serde_json::from_slice(bytes).context("时间线数据不完整")?;
            ensure!(
                format!("timeline/{:016x}.json", v.id) == name && self.nodes.contains(&v.message),
                "时间线不属于当前作品"
            );
        } else {
            let json: serde_json::Value = serde_json::from_slice(bytes).context("存档记录损坏")?;
            ensure!(json.is_object() || json.is_array(), "存档记录无效");
            if name == "read-progress.json" {
                let nodes = json["nodes"].as_array().context("已读记录无效")?;
                ensure!(
                    nodes
                        .iter()
                        .all(|s| s.as_str().is_some_and(|id| self.nodes.contains(id))),
                    "已读记录不属于当前作品"
                );
            }
        }
        Ok(())
    }

    pub fn export(&self, dest: &Path) -> Result<usize> {
        self.check()?;
        let mut files = Vec::new();
        for sub in std::iter::once("").chain(FOLDERS) {
            let dir = self.dir.join(sub);
            if dir.is_symlink() || !dir.try_exists()? {
                continue;
            }
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let file = entry.file_name().to_string_lossy().into_owned();
                let name = if sub.is_empty() {
                    file
                } else {
                    format!("{sub}/{file}")
                };
                if allowed(&name, self.after) {
                    files.push((name, entry.path()));
                }
            }
        }
        ensure!(!files.is_empty(), "当前作品还没有可以导出的进度");
        ensure!(files.len() <= MAX_FILES, "备份文件数量超出限制");
        let mut file = File::create_new(dest).context("无法创建备份，请选择其他位置")?;
        let result = (|| -> Result<()> {
            let mut zip = ZipWriter::new(&mut file);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file(INDEX, options)?;
            serde_json::to_writer(
                &mut zip,
                &Index {
                    version: 1,
                    story: self.id.clone(),
                    files: files.len(),
                },
            )?;
            let mut sum = 0;
            for (name, path) in &files {
                let mut bytes = Vec::new();
                File::open(path)?
                    .take(MAX_FILE + 1)
                    .read_to_end(&mut bytes)?;
                sum += bytes.len() as u64;
                ensure!(
                    bytes.len() as u64 <= MAX_FILE && sum <= MAX_TOTAL,
                    "备份过大"
                );
                self.check_file(name, &bytes)?;
                zip.start_file(name.as_str(), options)?;
                zip.write_all(&bytes)?;
            }
            zip.finish()?.sync_all()?;
            Ok(())
        })();
        drop(file);
        if result.is_err() {
            let _ = fs::remove_file(dest);
        }
        result?;
        Ok(files.len())
    }

    pub fn preview(&self, path: &Path) -> Result<Prepared> {
        self.check()?;
        let mut zip =
            ZipArchive::new(File::open(path)?).context("请选择 remake 导出的 ZIP 存档包")?;
        ensure!((2..=MAX_FILES + 1).contains(&zip.len()), "备份内容无效");
        let index: Index =
            serde_json::from_reader(zip.by_name(INDEX).context("缺少作品信息")?.take(1024))
                .context("无效的备份信息")?;
        ensure!(
            index.version == 1 && index.story == self.id,
            "这份备份不属于当前作品，未导入"
        );
        ensure!(index.files == zip.len() - 1, "备份文件不完整");
        let root = self.dir.parent().context("无法定位存档目录")?;
        fs::create_dir_all(root)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%f").to_string();
        let stage = root.join(format!(".restore-{stamp}"));
        fs::create_dir(&stage)?;
        let prepared = Prepared {
            stage,
            dir: self.dir.clone(),
            backup: root.join(format!("{}.backup-{stamp}", self.id)),
            count: index.files,
        };
        let mut total = 0;
        for i in 0..zip.len() {
            let entry = zip.by_index(i)?;
            let name = entry.name()?.into_owned();
            if name == INDEX {
                continue;
            }
            ensure!(
                allowed(&name, self.after) && entry.is_file() && !entry.is_symlink(),
                "存档包中有无效路径"
            );
            let size = entry.size();
            ensure!(size <= MAX_FILE && total + size <= MAX_TOTAL, "存档包过大");
            total += size;
            let mut data = Vec::new();
            entry.take(size + 1).read_to_end(&mut data)?;
            ensure!(data.len() as u64 == size, "备份已损坏");
            self.check_file(&name, &data)?;
            let dest = prepared.stage.join(name);
            fs::create_dir_all(dest.parent().unwrap())?;
            File::create_new(dest)?.write_all(&data)?;
        }
        Ok(prepared)
    }
}

pub struct Prepared {
    stage: PathBuf,
    dir: PathBuf,
    backup: PathBuf,
    pub count: usize,
}
impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.stage);
    }
}

impl Prepared {
    pub fn install(self, current: &Path) -> Result<()> {
        ensure!(
            current == self.dir && !current.is_symlink(),
            "当前作品已切换，已取消导入"
        );
        let exists = current.try_exists()?;
        if exists {
            ensure!(!self.backup.try_exists()?, "备份目录已经存在");
            fs::rename(current, &self.backup).context("无法保留原进度")?;
        }
        if let Err(err) = fs::rename(&self.stage, current) {
            if exists {
                fs::rename(&self.backup, current).context("原进度仍在备份目录中")?;
            }
            return Err(err).context("导入失败，已保留原进度");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_only_transfers_the_active_work() -> Result<()> {
        let root = std::env::temp_dir().join(format!("remake-profile-test-{}", std::process::id()));
        fs::create_dir(&root)?;
        let work = |id: &str, after| Work {
            id: id.into(),
            dir: root.join(id),
            after,
            nodes: HashSet::from(["scene".into()]),
        };
        let main = work("main", false);
        let after = work("after", true);
        for profile in [&main, &after] {
            fs::create_dir(&profile.dir)?;
            let data = serde_json::json!({"version":1,"story_id":profile.id,"node_id":"scene","history":[]});
            fs::write(profile.dir.join("resume.json"), data.to_string())?;
            fs::write(profile.dir.join("slot-1.json"), data.to_string())?;
            fs::create_dir(profile.dir.join("timeline"))?;
            fs::write(
                profile.dir.join("timeline/0000000000000001.json"),
                r#"{"id":1,"message":"scene"}"#,
            )?;
            fs::write(profile.dir.join("settings.json"), "private")?;
        }
        let main_zip = root.join("main.zip");
        let after_zip = root.join("after.zip");
        assert_eq!(main.export(&main_zip)?, 3);
        assert_eq!(after.export(&after_zip)?, 3);
        assert!(main.preview(&after_zip).is_err());
        assert!(after.preview(&main_zip).is_err());
        assert!(after.preview(&after_zip)?.install(&main.dir).is_err());
        let before = fs::read(main.dir.join("slot-1.json"))?;
        fs::write(after.dir.join("slot-1.json"), &before)?;
        assert!(after.export(&root.join("mixed.zip")).is_err());
        let ready = after.preview(&after_zip)?;
        assert_eq!(ready.count, 3);
        let backup = ready.backup.clone();
        ready.install(&after.dir)?;
        assert_eq!(fs::read(main.dir.join("slot-1.json"))?, before);
        assert_eq!(fs::read(backup.join("slot-1.json"))?, before);
        assert_ne!(fs::read(after.dir.join("slot-1.json"))?, before);
        assert!(!after.dir.join("settings.json").exists());
        assert!(after.dir.join("timeline/0000000000000001.json").exists());
        for name in [
            "../main/slot-1.json",
            "timeline/../../x",
            "slot-0.json",
            "/resume.json",
            "gallery.json",
        ] {
            assert!(!allowed(name, false));
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
