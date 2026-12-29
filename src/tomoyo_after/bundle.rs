//! The distribution contains authored data only. Player imports live outside
//! this tree. A chain of ZIPs is validated and committed as one edition.
use crate::expansion_ui::{self, Presentation};
use anyhow::{Context, Result, ensure};
use clannad_update::{
    WorkId,
    archive::{ExtractLimits, unpack_zip},
    expansion::ExpansionStore,
    sha256_file, valid_sha256_hex, validate_safe_rel_path,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const WORK: WorkId = WorkId::TomoyoAfter;
const REQUIRED: [&str; 12] = [
    expansion_ui::ATLAS,
    expansion_ui::FILE,
    "layout.json",
    "scenes.json",
    "loops.json",
    "nodes.json",
    "stage.json",
    "clips.json",
    "localization.json",
    "sources.json",
    "images.json",
    "art-q98/manifest.json",
];
static RESTART: AtomicBool = AtomicBool::new(false);

pub fn dev_dirs() -> Vec<PathBuf> {
    #[cfg(debug_assertions)]
    if std::env::var_os("TOMOYO_ORIGINAL").is_some() {
        return vec![PathBuf::from("assets/tomoyo-after")];
    }
    Vec::new()
}

pub fn restart_required() -> bool {
    RESTART.load(Ordering::Acquire)
}

pub fn changed() {
    if clannad_remake::content::installed().is_some() {
        RESTART.store(true, Ordering::Release);
    }
}

// The lock is outside the managed edition so uninstall cannot delete it.
pub fn lock() -> Result<fs::File> {
    let dir = crate::updates::data_local_dir()?.join("expansions");
    fs::create_dir_all(&dir)?;
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("tomoyo-after.lock"))?;
    #[cfg(not(target_os = "horizon"))]
    file.try_lock()
        .context("《智代 After》正在导入或更新，请稍后再试")?;
    Ok(file)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    schema: u32,
    work: WorkId,
    revision: u32,
    base_revision: u32,
    files: BTreeMap<String, String>,
}

impl Index {
    fn validate(&self, current: u32, expected: Option<(u32, bool)>) -> Result<()> {
        let full = self.base_revision == 0;
        ensure!(
            self.schema == 2 && self.work == WORK && self.revision > 0,
            "不是支持的智代 After 篇章包"
        );
        ensure!(
            expected.is_none_or(|pair| pair == (self.revision, full)),
            "篇章包与发布清单不一致"
        );
        if full {
            ensure!(self.revision >= current, "不能覆盖已安装的更高修订版");
        } else {
            ensure!(
                self.base_revision == current && current.checked_add(1) == Some(self.revision),
                "差分包需要先安装修订 #{}，当前为 #{}",
                self.base_revision,
                current
            );
        }
        ensure!(
            self.files.len() <= 4096 && REQUIRED.iter().all(|key| self.files.contains_key(*key)),
            "智代 After 篇章清单不完整"
        );
        for (name, hash) in &self.files {
            validate_safe_rel_path(name)?;
            let atom = |s: &str| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            };
            let webp = name
                .strip_prefix("art-q98/")
                .and_then(|s| s.strip_suffix(".webp"))
                .and_then(|s| s.split_once('/'))
                .is_some_and(|(dir, id)| atom(dir) && atom(id));
            ensure!(
                (webp || REQUIRED.contains(&name.as_str())) && valid_sha256_hex(hash),
                "篇章文件不在允许范围内或校验值无效：{name}"
            );
        }
        Ok(())
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn validate_edition(remake: &Path, tmp: &Path, saves: &Path, count: usize) -> Result<()> {
    let read = |name: &str| fs::read(remake.join(name));
    let mut layout: serde_json::Value = serde_json::from_slice(&read("layout.json")?)?;
    let sources: BTreeMap<String, Vec<String>> = serde_json::from_slice(&read("sources.json")?)?;
    let images: BTreeMap<String, (String, usize)> = serde_json::from_slice(&read("images.json")?)?;
    let clips: BTreeMap<String, (String, u32)> = serde_json::from_slice(&read("clips.json")?)?;
    ensure!(
        sources.contains_key("mov/op00.mpg")
            && sources
                .values()
                .all(|list| !list.is_empty() && list.iter().all(|hash| valid_sha256_hex(hash))),
        "原版资源索引无效"
    );
    for kind in ["music", "effects", "voices"] {
        for (id, name) in layout[kind].as_object().context("原版音频索引缺失")? {
            ensure!(
                id == "OP00" || sources.contains_key(name.as_str().context("音频引用无效")?),
                "音频引用缺失 {id}"
            );
            if kind == "voices" {
                ensure!(clips.contains_key(id), "语音索引缺失 {id}");
            }
        }
    }
    let mut art_count = 0;
    for item in layout["art"].as_array().context("缺少外传美术")? {
        let id = item["resource"].as_str().context("图片编号无效")?;
        let path = item["path"].as_str().context("图片路径无效")?;
        if path.starts_with("art/") {
            art_count += 1;
        } else {
            ensure!(
                path == format!("images/{id}.png")
                    && images
                        .get(id)
                        .is_some_and(|(key, _)| sources.contains_key(key)),
                "原版画面引用缺失 {id}"
            );
        }
    }
    ensure!(
        count == REQUIRED.len() + art_count,
        "美术文件数量与布局不符"
    );
    Presentation::read(remake)?
        .check_references(&layout, &serde_json::from_slice(&read("scenes.json")?)?)?;
    // Resolve all authored string references in scratch space. The actual
    // import still verifies SEEN and binds the player's language separately.
    fs::create_dir(tmp.join("edition"))?;
    super::script::prepare(&[], false, remake, tmp, &mut layout)?;
    clannad_remake::content::verify_tomoyo_edition(remake, tmp, layout, saves)
}

pub struct Package {
    pub path: PathBuf,
    // Online downloads are bound to the signed revision and package type.
    pub expected: Option<(u32, bool)>,
}

fn read_index(path: &Path) -> Result<Index> {
    let file =
        fs::File::open(path).with_context(|| format!("无法打开篇章包 {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .with_context(|| format!("篇章 ZIP 格式无效：{}", path.display()))?;
    let entry = zip
        .by_name("expansion.json")
        .with_context(|| format!("请选择《智代 After》篇章 ZIP：{}", path.display()))?;
    serde_json::from_reader(entry.take(4 << 20))
        .with_context(|| format!("expansion.json 格式无效：{}", path.display()))
}

fn order_chain(entries: Vec<(u32, u32, PathBuf)>) -> Result<Vec<PathBuf>> {
    let mut full = Vec::new();
    let mut deltas = Vec::new();
    let mut seen = BTreeSet::new();
    for (revision, base, path) in entries {
        ensure!(revision > 0, "篇章包修订号无效：{}", path.display());
        ensure!(seen.insert(revision), "篇章包修订 #{revision} 重复");
        if base == 0 {
            full.push((revision, path));
        } else {
            deltas.push((revision, path));
        }
    }
    ensure!(
        full.len() <= 1,
        "一次只能安装一个完整篇章包，请只保留最新完整包及后续差分"
    );
    let mut ordered: Vec<PathBuf> = full.into_iter().map(|(_, path)| path).collect();
    deltas.sort_by_key(|(revision, _)| *revision);
    ordered.extend(deltas.into_iter().map(|(_, path)| path));
    Ok(ordered)
}

/// Orders offline ZIPs by revision instead of filename, then installs them as
/// one atomic edition. A delta chain is applied in ascending order.
pub fn install_paths(paths: &[PathBuf]) -> Result<String> {
    ensure!(!paths.is_empty(), "没有可安装的篇章包");
    let mut entries = Vec::with_capacity(paths.len());
    for path in paths {
        let index = read_index(path)?;
        ensure!(
            index.schema == 2 && index.work == WORK,
            "不是支持的智代 After 篇章包：{}",
            path.display()
        );
        entries.push((index.revision, index.base_revision, path.clone()));
    }
    let packages: Vec<Package> = order_chain(entries)?
        .into_iter()
        .map(|path| Package {
            path,
            expected: None,
        })
        .collect();
    install(&packages)
}

pub fn install(packages: &[Package]) -> Result<String> {
    let _lock = lock()?;
    let saves = clannad_remake::persistence::save_directory()?.join(WORK.story_id());
    let store = crate::updates::expansion_store()?;
    let (revision, presentation_only) = install_into(&store, &saves, packages)?;
    if !presentation_only {
        changed();
    }
    clannad_remake::content::unload_extra(&WORK);
    let next = if restart_required() {
        "请重启游戏后进入。"
    } else if presentation_only {
        "下次进入篇章时应用新界面。"
    } else {
        "通关本篇智代线后可在 Extras 中导入原版游戏。"
    };
    Ok(format!("《智代 After》修订 #{revision} 已安装。{next}"))
}

pub(super) fn install_into(
    store: &ExpansionStore,
    saves: &Path,
    packages: &[Package],
) -> Result<(u32, bool)> {
    ensure!(!packages.is_empty(), "没有可安装的篇章包");
    let root = store.work_root(&WORK);
    fs::create_dir_all(&root)?;
    let tmp = root.join(".unpack");
    if tmp.try_exists()? {
        fs::remove_dir_all(&tmp)?;
    }
    fs::create_dir(&tmp)?;
    let _cleanup = Scratch(tmp.clone());
    let tmp = tmp.canonicalize()?;
    let mut current = store.installed_revision(&WORK);
    let mut prior = if current == 0 {
        store.active_dir(&WORK)
    } else {
        store.active_dir(&WORK).canonicalize()?
    };
    let mut tag = String::new();
    let mut count = 0;
    // Derive activation from the actual payload, never from release notes.
    // A full edition or any non-UI file in the chain invalidates the loaded book.
    let mut presentation_only = true;
    for (i, package) in packages.iter().enumerate() {
        let dir = tmp.join(i.to_string());
        let limits = ExtractLimits {
            max_files: 4097,
            max_single_file_bytes: 64 << 20,
            max_total_bytes: 1 << 30,
        };
        let entries = unpack_zip(&package.path, &dir, limits, |_| {})?;
        let index: Index = serde_json::from_slice(
            &fs::read(dir.join("expansion.json")).context("请选择《智代 After》篇章 ZIP")?,
        )?;
        index.validate(current, package.expected)?;
        let full = index.base_revision == 0;
        ensure!(!full || i == 0, "请先安装完整包，再应用差分");
        presentation_only &= !full;
        let payload = dir.join("assets/tomoyo-after");
        let mut names = BTreeSet::new();
        for path in entries {
            ensure!(names.insert(path.clone()), "篇章包包含重复文件");
            if path != Path::new("expansion.json") {
                let name = path
                    .strip_prefix("assets/tomoyo-after")?
                    .to_str()
                    .context("文件名无效")?;
                presentation_only &= expansion_ui::is_presentation_file(name);
                ensure!(index.files.contains_key(name), "篇章内含未声明文件：{name}");
            }
        }
        for (name, hash) in &index.files {
            let new = payload.join(name);
            if !new.is_file() {
                ensure!(!full, "完整包缺少文件：{name}");
                let old = prior
                    .join(name)
                    .canonicalize()
                    .with_context(|| format!("差分缺少基准文件：{name}"))?;
                ensure!(
                    old.starts_with(&prior) && old.is_file(),
                    "差分引用无效：{name}"
                );
                fs::create_dir_all(new.parent().unwrap())?;
                if fs::hard_link(&old, &new).is_err() {
                    fs::copy(&old, &new)?;
                }
            }
            // The final inventory authenticates every retained file, including
            // files reused from an older edition or an intermediate delta.
            if i + 1 == packages.len() {
                ensure!(sha256_file(&new)?.1 == *hash, "篇章文件校验失败：{name}");
            }
        }
        current = index.revision;
        tag = format!(
            "{}-tomoyo-after-r{current}",
            if full { "expansion" } else { "content" }
        );
        prior = payload;
        count = index.files.len();
    }
    validate_edition(&prior, &tmp, saves, count)?;
    store.install_verified_edition(&WORK, current, &tag, &prior)?;
    Ok((current, presentation_only))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_chain_orders_full_before_deltas_by_revision() -> Result<()> {
        let path = |name: &str| PathBuf::from(name);
        let ordered = order_chain(vec![
            (2, 1, path("content-tomoyo-after-r2.zip")),
            (1, 0, path("expansion-tomoyo-after-r1.zip")),
            (3, 2, path("content-tomoyo-after-r3.zip")),
        ])?;
        assert_eq!(
            ordered,
            vec![
                path("expansion-tomoyo-after-r1.zip"),
                path("content-tomoyo-after-r2.zip"),
                path("content-tomoyo-after-r3.zip")
            ]
        );
        assert_eq!(
            order_chain(vec![
                (3, 2, path("r3.zip")),
                (2, 1, path("r2.zip")),
            ])?,
            vec![path("r2.zip"), path("r3.zip")]
        );
        assert!(order_chain(vec![(1, 0, path("a.zip")), (2, 0, path("b.zip"))]).is_err());
        assert!(order_chain(vec![(2, 1, path("a.zip")), (2, 1, path("b.zip"))]).is_err());
        Ok(())
    }
}
