//! Read a player's RealLive installation. The game never executes anything from it.
use super::{media, script};
use anyhow::{Context, Result, bail, ensure};
use clannad_remake::content;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub type Files = BTreeMap<String, PathBuf>;
pub type Progress<'a> = &'a dyn Fn(&'static str);
type Sums = BTreeMap<String, Vec<String>>;
const OWNED: &str = ".remake-after-import";
const VERSION: &[u8] = b"ta-cache-1";

pub fn edition() -> Result<PathBuf> {
    let store = crate::updates::expansion_store()?;
    if let Some(dir) = store.resolve_remake_dir(
        &clannad_update::WorkId::TomoyoAfter,
        &super::bundle::dev_dirs(),
    ) {
        return Ok(dir.canonicalize()?);
    }
    #[cfg(target_os = "horizon")]
    bail!("未安装《智代 After》资源包，请将篇章 ZIP 放到 SD 卡的 switch/clannad-remake/import/expansions/，再在「环境设置 → 系统 → 检查更新」中离线安装");
    #[cfg(not(target_os = "horizon"))]
    bail!("未安装《智代 After》资源包，请在「环境设置 → 系统 → 检查更新 → 追加篇章」安装")
}

// Visit only a few wrapper folders. Do not follow arbitrary links or search the whole disk.
fn discover(folder: &Path) -> Result<(PathBuf, Vec<u8>, bool)> {
    let root = folder
        .canonicalize()
        .context("无法打开原版目录，请重新选择")?;
    let mut queue = VecDeque::from([(root, 0)]);
    let mut count = 0;
    let mut unsupported = false;
    while let Some((path, level)) = queue.pop_front() {
        count += 1;
        if count > 256 {
            break;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        let mut seen = None;
        let mut dirs = Vec::new();
        for e in entries.flatten().take(4096) {
            if e.file_name().eq_ignore_ascii_case("SEEN.TXT") && e.file_type()?.is_file() {
                seen = Some(e.path());
            }
            if e.file_type()?.is_dir() {
                if dirs.len() + queue.len() < 256 {
                    dirs.push(e.path())
                }
            }
        }
        if let Some(file) = seen {
            if file.metadata()?.len() <= 8 * 1024 * 1024 {
                let bytes = fs::read(&file).context("无法读取原版脚本 SEEN.TXT")?;
                if let Ok(japanese) = script::language(&bytes) {
                    return Ok((path, bytes, japanese));
                }
            }
            unsupported = true;
            continue;
        }
        if level < 3 {
            dirs.sort();
            queue.extend(dirs.into_iter().map(|d| (d, level + 1)));
        }
    }
    ensure!(
        !unsupported,
        "此版 SEEN.TXT 暂不支持，请选择《智代 After》RealLive 版安装目录"
    );
    bail!("没找到 SEEN.TXT。请选择《智代 After》RealLive 版安装目录")
}

fn entries(dir: &Path) -> Result<Files> {
    let mut out = Files::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_symlink() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        let file = e.path();
        ensure!(
            out.insert(name.clone(), file).is_none(),
            "原版目录中有重名文件 {name}"
        );
    }
    Ok(out)
}

fn scan(root: &Path, sums: &Sums) -> Result<Files> {
    let root_files = entries(root)?;
    let mut out = Files::new();
    for dir in ["koe", "bgm", "wav", "mov", "g00"] {
        let path = root_files.get(dir).with_context(|| {
            format!("缺少原版 {} 文件夹，请选择完整安装目录", dir.to_uppercase())
        })?;
        let list = entries(path).with_context(|| format!("无法读取 {dir} 文件夹"))?;
        for key in sums.keys().filter(|k| k.starts_with(&format!("{dir}/"))) {
            let name = key.split_once('/').unwrap().1;
            let file = list
                .get(name)
                .or_else(|| {
                    name.strip_suffix(".nwk")
                        .and_then(|id| list.get(&format!("{id}.ovk")))
                })
                .with_context(|| format!("原版资源缺失 {key}"))?;
            ensure!(file.is_file(), "无法读取 {key}");
            out.insert(key.clone(), file.clone());
        }
    }
    ensure!(out.len() == sums.len(), "外传媒体清单不完整");
    Ok(out)
}

fn stamp(hash: &mut Sha256, path: &Path) -> Result<()> {
    let m = path.metadata()?;
    ensure!(
        m.is_file() && m.len() > 0,
        "资源无效 {}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(m.len().to_le_bytes());
    hash.update(
        m.modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .to_le_bytes(),
    );
    Ok(())
}
fn verify(files: &Files, sums: &Sums, progress: Progress) -> Result<()> {
    let mut buf = vec![0; 512 * 1024];
    for (key, path) in files {
        progress(match key.split('/').next().unwrap() {
            "koe" => "正在核对《智代 After》角色语音…",
            "g00" => "正在核对日期、画面文字和片尾素材…",
            "mov" => "正在核对《智代 After》片头影片…",
            _ => "正在核对《智代 After》音乐和音效…",
        });
        let mut hash = Sha256::new();
        let mut f = fs::File::open(path).with_context(|| format!("无法读取 {key}"))?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        let value = format!("{:x}", hash.finalize());
        ensure!(
            sums[key].contains(&value),
            "原版资源损坏或版本不符，请检查 {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    Ok(())
}

fn valid(cache: &Path, token: &str) -> bool {
    let Ok(bytes) = fs::read(cache.join("complete.json")) else {
        return false;
    };
    let Ok((saved, sizes)) = serde_json::from_slice::<(String, BTreeMap<String, u64>)>(&bytes)
    else {
        return false;
    };
    saved == token
        && [
            "manifest.json",
            "edition/story.json",
            "edition/direction.json",
            "edition/music-loops.json",
            "opening/op00.wav",
            "opening/op00.mjpg",
            "opening/op00.sizes",
        ]
        .iter()
        .all(|&key| sizes.contains_key(key))
        && sizes.into_iter().all(|(name, n)| {
            Path::new(&name)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
                && cache
                    .join(name)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == n && n != 0)
        })
}

fn commit(tmp: &Path, cache: &Path, token: &str) -> Result<()> {
    let mut sizes = BTreeMap::new();
    for sub in ["", "images", "bgm", "wav", "opening", "edition"] {
        for file in fs::read_dir(tmp.join(sub))? {
            let file = file?;
            if file.file_type()?.is_file() {
                let p = file.path();
                sizes.insert(p.strip_prefix(tmp)?.to_owned(), p.metadata()?.len());
            }
        }
    }
    fs::write(
        tmp.join("complete.json"),
        serde_json::to_vec(&(token, sizes))?,
    )?;
    let old = tmp.with_extension("previous");
    let had = cache.try_exists()?;
    if had {
        fs::rename(cache, &old)?;
    }
    if let Err(err) = fs::rename(tmp, cache) {
        if had {
            fs::rename(&old, cache)?;
        }
        return Err(err.into());
    }
    if had {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

pub fn load(
    folder: &Path,
    parent: &Path,
    texture_base: usize,
    progress: Progress,
) -> Result<PathBuf> {
    progress("正在查找《智代 After》原版资源…");
    let remake = edition()?;
    let (root, bytes, japanese) = discover(folder)?;
    fs::create_dir_all(parent)?;
    let parent = parent.canonicalize()?;
    let cache = parent.join("tomoyo-after-cache");
    let tmp = parent.join(".tomoyo-after-importing");
    let old = tmp.with_extension("previous");
    for path in [&cache, &tmp, &old] {
        ensure!(
            !path.is_symlink() && !path.starts_with(&root) && !root.starts_with(path),
            "请将原版与 remake 导入缓存目录分开"
        );
    }
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(parent.join("tomoyo-after-import.lock"))?;
    // The console runs one game instance and its save-data filesystem offers no
    // advisory locks; the SD-card lock file only documents the import directory.
    #[cfg(not(target_os = "horizon"))]
    lock.try_lock()
        .context("另一个游戏窗口正在导入智代 After，请稍后重试")?;
    #[cfg(target_os = "horizon")]
    let _ = &lock;
    for path in [&cache, &tmp, &old] {
        if path.try_exists()? {
            ensure!(
                fs::read(path.join(OWNED)).is_ok_and(|v| v == b"tomoyo-after"),
                "外传缓存位置已被其他目录占用，请检查 {}",
                path.display()
            );
        }
    }
    // A previous process may have stopped between the two directory renames.
    if old.is_dir() {
        if cache.try_exists()? {
            fs::remove_dir_all(&old)?;
        } else {
            fs::rename(&old, &cache)?;
        }
    }
    // Only an importer holding this lock may discard interrupted local work.
    if tmp.try_exists()? {
        fs::remove_dir_all(&tmp)?;
    }
    let sums: Sums = serde_json::from_slice(&fs::read(remake.join("sources.json"))?)?;
    let files = scan(&root, &sums)?;
    let mut layout: Value = serde_json::from_slice(&fs::read(remake.join("layout.json"))?)?;
    let mut hash = Sha256::new();
    hash.update(VERSION);
    hash.update(&bytes);
    for file in files.values() {
        stamp(&mut hash, file)?;
    }
    for file in [
        "layout",
        "loops",
        "nodes",
        "stage",
        "clips",
        "localization",
        "sources",
        "images",
    ] {
        hash.update(fs::read(remake.join(format!("{file}.json")))?);
    }
    // The Switch cannot run FFmpeg: the opening comes from the player's
    // preprocessed SD files, so replacing them must invalidate a cached import.
    #[cfg(target_os = "horizon")]
    for file in super::media::prepared_opening_sources()? {
        stamp(&mut hash, &file)?;
    }
    let token = format!("{:x}", hash.finalize());
    let cached = valid(&cache, &token);
    if !cached {
        verify(&files, &sums, progress)?;
    }
    let voices = media::voices(&files, &remake)?;
    if !cached {
        fs::create_dir(&tmp)?;
        let mut run = || -> Result<()> {
            fs::write(tmp.join(OWNED), b"tomoyo-after")?;
            for sub in ["images", "bgm", "wav", "opening", "edition"] {
                fs::create_dir(tmp.join(sub))?;
            }
            progress("正在导入《智代 After》剧情和选项…");
            script::prepare(&bytes, japanese, &remake, &tmp, &mut layout)?;
            media::prepare(&files, &remake, &tmp, &mut layout, progress)?;
            fs::write(tmp.join("manifest.json"), serde_json::to_vec(&layout)?)?;
            for path in files.values() {
                ensure!(path.is_file(), "原版目录已断开，请重新选择安装目录");
            }
            commit(&tmp, &cache, &token)
        };
        if let Err(e) = run() {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
    }
    progress("正在载入《智代 After》…");
    let player = content::Player {
        original: root.clone(),
        remake,
        voices: Box::new(voices),
        japanese,
    };
    if let Err(e) = content::install(&cache, texture_base, player) {
        // Do not reuse a structurally invalid cache even if file sizes match.
        let _ = fs::remove_file(cache.join("complete.json"));
        return Err(e.context("《智代 After》载入失败，请检查安装包并重新导入"));
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_unrelated_manifests_and_resolves_mixed_case_banks() -> Result<()> {
        let root = std::env::temp_dir().join(format!("ta-scan-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::write(root.join("manifest.json"), b"{}")?;
        assert!(discover(&root).is_err());
        fs::write(root.join("Seen.txt"), b"not a supported script")?;
        assert!(discover(&root).is_err());
        for dir in ["KoE", "bGm", "Wav", "MOV", "g00"] {
            fs::create_dir(root.join(dir))?;
        }
        fs::write(root.join("KoE/Z0001.Nwk"), b"bank one")?;
        fs::write(root.join("KoE/Z0002.OVK"), b"bank two")?;
        let sums = Sums::from([
            ("koe/z0001.nwk".into(), vec![]),
            ("koe/z0002.nwk".into(), vec![]),
        ]);
        let found = scan(&root, &sums)?;
        assert_eq!(found["koe/z0002.nwk"], root.join("KoE/Z0002.OVK"));
        assert!(verify(&found, &sums, &|_| {}).is_err());
        fs::remove_file(root.join("KoE/Z0001.Nwk"))?;
        assert!(scan(&root, &sums).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
