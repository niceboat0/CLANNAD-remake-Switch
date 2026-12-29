use crate::story::Snapshot;
use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Full stage snapshots and rollback history span both completed days.
pub const MAX_SAVE_BYTES: u64 = 16 * 1024 * 1024;

/// The Switch keeps saves in the console's save data when installed as a title (NSP), or on
/// the SD card for the .nro (src/switch.rs).
#[cfg(target_os = "horizon")]
pub fn save_directory() -> Result<PathBuf> {
    Ok(crate::switch::save_root())
}

#[cfg(not(target_os = "horizon"))]
pub fn save_directory() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")
        .context("无法定位用户存档目录")?;
    Ok(dirs.data_local_dir().join("saves"))
}

/// Wall-clock POSIX seconds stamped into a new save. The console's save-data filesystem gives
/// files no timestamps (libnx leaves st_mtime at 0 when the filesystem reports none), so a save
/// carries its own time instead of relying on the filesystem.
#[cfg(target_os = "horizon")]
fn save_clock() -> Option<u64> {
    crate::switch::wall_clock_secs()
}

#[cfg(not(target_os = "horizon"))]
fn save_clock() -> Option<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

pub(crate) fn snapshot_bytes(snapshot: &Snapshot) -> Result<Vec<u8>> {
    let mut record = snapshot.clone();
    // Keep a caller-supplied time; otherwise stamp this save with the current clock.
    if record.saved_at.is_none() {
        record.saved_at = save_clock();
    }
    let bytes = serde_json::to_vec_pretty(&record)?;
    ensure!(bytes.len() as u64 <= MAX_SAVE_BYTES, "存档内容超出容量上限");
    Ok(bytes)
}

pub fn write_snapshot(path: &Path, snapshot: &Snapshot) -> Result<()> {
    let bytes = snapshot_bytes(snapshot)?;
    write_bytes(path, &bytes)
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("存档路径无效")?;
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("tmp");
    ensure!(bytes.len() as u64 <= MAX_SAVE_BYTES, "存档内容超出容量上限");
    let mut file = File::create(&temporary).context("无法创建存档")?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path).context("无法完成存档写入")?;
    #[cfg(target_os = "horizon")]
    crate::switch::commit_saves()?;
    Ok(())
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = fs::metadata(path).context("这里还没有存档")?;
    if !meta.is_file() || meta.len() > MAX_SAVE_BYTES {
        bail!("存档文件大小异常");
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)?
        .take(MAX_SAVE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_SAVE_BYTES, "存档文件大小异常");
    Ok(bytes)
}

pub fn read_snapshot(path: &Path) -> Result<Snapshot> {
    read_json(path)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&read_bytes(path)?).context("存档损坏，无法读取")
}

/// Archive cards only need the current scene. Leave the potentially large
/// playback history on disk until a player actually restores the slot.
#[derive(serde::Deserialize)]
pub struct SavePreview {
    #[serde(default)]
    pub saved_at: Option<u64>,
    pub version: u32,
    pub story_id: String,
    pub node_id: String,
    #[serde(rename = "history")]
    _history: Vec<serde::de::IgnoredAny>,
    #[serde(default)]
    pub review: bool,
    #[serde(default)]
    pub timeline_visit: Option<(u64, Option<usize>)>,
    #[serde(default)]
    pub direction: Option<crate::direction::PlaybackSnapshot>,
}

pub fn read_preview(path: &Path) -> Result<(SavePreview, PathBuf)> {
    read_with_backup(path)
}

/// One independent generation for each fixed slot. Branch saves already rotate.
pub fn write_protected(path: &Path, snapshot: &Snapshot) -> Result<()> {
    let bytes = snapshot_bytes(snapshot)?;
    ensure!(bytes.len() as u64 <= MAX_SAVE_BYTES, "存档内容超出容量上限");
    let backup = path.with_extension("json.bak");
    if !path.try_exists()? {
        // No previous generation yet. Also replace stale backups of deleted slots.
        write_bytes(&backup, &bytes).context("无法建立存档备份")?;
    } else if let Ok(previous) = read_bytes(path)
        && previous != bytes
        && serde_json::from_slice::<Snapshot>(&previous)
            .is_ok_and(|old| old.version == snapshot.version && old.story_id == snapshot.story_id)
    {
        write_bytes(&backup, &previous).context("无法更新存档备份")?;
    } else if !backup.try_exists()? {
        // An existing slot may predate backups, including an identical re-save.
        write_bytes(&backup, &bytes).context("无法建立存档备份")?;
    }
    write_bytes(path, &bytes)
}

/// Do not resurrect a deleted slot or silently replace an incompatible save.
/// Return the actual file for the archive timestamp and recovery notice.
pub fn read_protected(path: &Path) -> Result<(Snapshot, PathBuf)> {
    read_with_backup(path)
}

fn read_with_backup<T: serde::de::DeserializeOwned>(path: &Path) -> Result<(T, PathBuf)> {
    match read_json(path) {
        Ok(save) => Ok((save, path.to_owned())),
        Err(error) if path.is_file() => {
            let backup = path.with_extension("json.bak");
            read_json(&backup)
                .map(|save| (save, backup))
                .map_err(|_| error)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::story::Engine;
    #[test]
    fn fixed_slot_preserves_a_readable_generation_without_reviving_deleted_saves() {
        let dir = std::env::temp_dir().join(format!("springhill-backup-{}", std::process::id()));
        let path = dir.join("quick.json");
        let mut engine = Engine::parse(include_str!("../assets/story/opening.json")).unwrap();
        let first = engine.snapshot();
        write_snapshot(&path, &first).unwrap();
        write_protected(&path, &first).unwrap();
        assert_eq!(
            read_snapshot(&path.with_extension("json.bak")).unwrap(),
            first
        );
        engine.advance();
        let second = engine.snapshot();
        write_protected(&path, &second).unwrap();
        assert_eq!(
            read_protected(&path).unwrap(),
            (second.clone(), path.clone())
        );
        fs::write(&path, b"{").unwrap();
        let (preview, source) = read_preview(&path).unwrap();
        assert_eq!(preview.node_id, first.node_id);
        assert_eq!(source, path.with_extension("json.bak"));
        assert_eq!(
            read_protected(&path).unwrap(),
            (first.clone(), path.with_extension("json.bak"))
        );
        write_protected(&path, &second).unwrap();
        assert_eq!(
            read_snapshot(&path.with_extension("json.bak")).unwrap(),
            first
        );
        fs::remove_file(&path).unwrap();
        assert!(read_protected(&path).is_err());
        write_protected(&path, &second).unwrap();
        fs::write(&path, b"").unwrap();
        assert_eq!(read_protected(&path).unwrap().0, second);
        fs::write(path.with_extension("json.bak"), b"broken").unwrap();
        assert!(read_protected(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_write_can_replace_an_existing_save_and_round_trip() {
        let directory = std::env::temp_dir().join(format!(
            "springhill-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = directory.join("slot.json");
        let mut engine = Engine::parse(include_str!("../assets/story/opening.json")).unwrap();
        write_snapshot(&path, &engine.snapshot()).unwrap();
        engine.advance();
        write_snapshot(&path, &engine.snapshot()).unwrap();
        let mut round_trip = read_snapshot(&path).unwrap();
        // The stamp is the wall clock, not story state, so it is not part of the round trip.
        round_trip.saved_at = None;
        assert_eq!(round_trip, engine.snapshot());
        fs::write(&path, "broken JSON").unwrap();
        assert!(read_snapshot(&path).is_err());
        fs::remove_dir_all(directory).unwrap();
    }
}
