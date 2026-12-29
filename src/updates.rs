//! Public release catalogue. Neither local paths nor player data leave the machine.
use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, NaiveDate};
use clannad_update::{
    WorkId,
    archive::{ExtractLimits, unpack_zip},
    content_pack::{ApplyReport, ContentPackManifest},
    expansion::{ExpansionStatus, ExpansionStore},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
};

const REPO: &str = "MuRongxin/CLANNAD-remake";
const LIMIT: u64 = 64 * 1024;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum Kind {
    Game,
    Double,
    Quad,
}
impl Kind {
    pub const ALL: [Self; 3] = [Self::Game, Self::Double, Self::Quad];
    pub fn label(self) -> &'static str {
        match self {
            Self::Game => "游戏程序",
            Self::Double => "2× 高清素材包",
            Self::Quad => "4× 高清素材包",
        }
    }
}

/// Where managed game data (content overlays, expansion packs and scratch files) lives.
/// On the Switch this is the SD card root: expansions and content updates are far larger than
/// the console's save data, and the player updates them manually from the SD card.
pub fn data_local_dir() -> Result<PathBuf> {
    #[cfg(target_os = "horizon")]
    {
        Ok(PathBuf::from(clannad_remake::switch::SD_ROOT))
    }
    #[cfg(not(target_os = "horizon"))]
    {
        let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")
            .context("无法定位游戏数据目录")?;
        Ok(dirs.data_local_dir().to_path_buf())
    }
}

pub fn expansion_store() -> Result<ExpansionStore> {
    Ok(ExpansionStore::new(data_local_dir()?))
}

/// Switch installs expansions synchronously from the SD card, so no background task can
/// still be writing when the player enters the work.
pub fn tomoyo_busy() -> bool {
    false
}

/// Directory in which the player places offline expansion ZIPs (full and optional deltas).
pub fn expansion_import_dir() -> Result<PathBuf> {
    Ok(data_local_dir()?.join("import").join("expansions"))
}

/// Directory in which the player places offline v2 content pack ZIPs.
pub fn content_import_dir() -> Result<PathBuf> {
    Ok(data_local_dir()?.join("import").join("content"))
}

/// Lists the offline content pack ZIPs currently on the SD card.
pub fn list_content_zips() -> Result<Vec<PathBuf>> {
    let dir = content_import_dir()?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("无法读取 {}", dir.display())),
    };
    let mut zips: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        })
        .collect();
    zips.sort();
    Ok(zips)
}

fn read_content_manifest(path: &Path) -> Result<ContentPackManifest> {
    let file =
        std::fs::File::open(path).with_context(|| format!("无法打开内容包 {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .with_context(|| format!("内容包 ZIP 格式无效：{}", path.display()))?;
    let entry = zip
        .by_name("content.json")
        .with_context(|| format!("内容包缺少 content.json：{}", path.display()))?;
    serde_json::from_reader(entry.take(64 * 1024))
        .with_context(|| format!("content.json 格式无效：{}", path.display()))
}

/// Directory holding the main story's saves, derived from the current story id.
/// `WorkId::Main.story_id()` predates the current story identifier and is not used.
fn main_save_dir() -> Result<PathBuf> {
    #[derive(serde::Deserialize)]
    struct StoryId {
        id: String,
    }
    let story = clannad_remake::overlay::main_story_json();
    let parsed: StoryId = serde_json::from_str(&story).context("无法读取本篇剧情标识")?;
    ensure!(!parsed.id.is_empty(), "本篇剧情标识为空");
    Ok(clannad_remake::persistence::save_directory()?.join(parsed.id))
}

/// Installed main-story content revision and entry count.
pub fn installed_content() -> (u32, usize) {
    (
        clannad_remake::overlay::highest_revision(&WorkId::Main),
        clannad_remake::overlay::entry_count(&WorkId::Main),
    )
}

/// Applies every offline v2 content pack ZIP from `paths`, lowest revision first.
/// The caller reloads renderer caches once this returns.
pub fn install_content_packs(paths: &[PathBuf]) -> Result<String> {
    ensure!(!paths.is_empty(), "未找到内容包 ZIP 文件");
    let mut packs = Vec::with_capacity(paths.len());
    for path in paths {
        let manifest = read_content_manifest(path)?;
        ensure!(
            manifest.schema == 1,
            "不支持的内容包 schema 版本：{}",
            path.display()
        );
        ensure!(
            manifest.work == WorkId::Main,
            "内容包 {} 属于{}，Switch 只能离线安装本篇内容包；追加篇章请使用篇章包",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("ZIP"),
            manifest.work.title()
        );
        ensure!(
            manifest.revision > 0,
            "内容包修订号无效：{}",
            path.display()
        );
        packs.push((manifest.revision, path.clone()));
    }
    packs.sort_by_key(|(revision, _)| *revision);
    let save_dir = main_save_dir()?;
    let tmp_root = data_local_dir()?.join("tmp");
    let mut applied_groups = 0usize;
    let mut needs_title = false;
    let mut skipped = Vec::new();
    for (revision, path) in packs {
        let scratch = tmp_root.join(format!("unpack-content-main-r{revision}"));
        if scratch.exists() {
            std::fs::remove_dir_all(&scratch)
                .with_context(|| format!("无法清理临时目录 {}", scratch.display()))?;
        }
        let result = (|| -> Result<ApplyReport> {
            unpack_zip(&path, &scratch, ExtractLimits::default(), |_| {})?;
            clannad_remake::overlay::apply_content_pack(
                WorkId::Main,
                None,
                &save_dir,
                &scratch,
                VERSION,
                crate::ui::validate_update_asset,
            )
        })();
        let _ = std::fs::remove_dir_all(&scratch);
        let report = result?;
        skipped.extend(report.skipped_groups.iter().map(|group| {
            format!(
                "{}（{}）",
                group.group_id,
                group.reason.as_deref().unwrap_or("校验失败")
            )
        }));
        applied_groups += report.applied_groups.len();
        needs_title |= report.needs_title_switch;
    }
    if !skipped.is_empty() {
        bail!(
            "已安装 {applied_groups} 组，以下内容未生效，可重试：{}",
            skipped.join("、")
        );
    }
    if needs_title {
        Ok(format!(
            "已安装 {applied_groups} 组内容更新，回到标题页后生效。"
        ))
    } else {
        Ok(format!("已应用 {applied_groups} 组内容更新。"))
    }
}

/// Revision of the installed 《智代 After》 edition, when it is complete.
pub fn installed_tomoyo_revision() -> Option<u32> {
    let store = expansion_store().ok()?;
    let status = store.status(
        &WorkId::TomoyoAfter,
        &crate::tomoyo_after::bundle::dev_dirs(),
    );
    match status {
        ExpansionStatus::InstalledManaged(meta) => Some(meta.revision),
        ExpansionStatus::BundledFallback(_) => Some(0),
        ExpansionStatus::NotInstalled => None,
    }
}

/// Removes the managed expansion assets. Saves, progress and the player's original
/// installation directory are preserved by the store.
pub fn uninstall_tomoyo() -> Result<()> {
    ensure!(
        clannad_remake::content::active_work() != WorkId::TomoyoAfter,
        "请先返回本篇再移除追加篇章"
    );
    let _lock = crate::tomoyo_after::bundle::lock()?;
    let store = expansion_store()?;
    ensure!(
        matches!(
            store.status(
                &WorkId::TomoyoAfter,
                &crate::tomoyo_after::bundle::dev_dirs()
            ),
            ExpansionStatus::InstalledManaged(_)
        ),
        "未找到已安装的篇章包"
    );
    store.uninstall(&WorkId::TomoyoAfter, false)?;
    crate::tomoyo_after::bundle::changed();
    clannad_remake::overlay::init_work(WorkId::TomoyoAfter, None)?;
    clannad_remake::content::unload_extra(&WorkId::TomoyoAfter);
    Ok(())
}

pub fn date_number(date: &str) -> Option<u32> {
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveDate::parse_from_str(date, "%Y%m%d").ok()?;
    date.parse().ok()
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let piece = parts.next()?;
        if piece.len() > 5
            || (piece.len() > 1 && piece.starts_with('0'))
            || !piece.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *number = piece.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

#[derive(Debug, Deserialize)]
pub struct Release {
    pub tag: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub parts: u32,
    #[serde(default)]
    pub bytes: u64,
}
impl Release {
    pub fn newer_game(&self, installed: &str) -> bool {
        version(installed)
            .zip(self.tag.strip_prefix('v').and_then(version))
            .is_some_and(|(a, b)| b > a)
    }
    pub fn pack_date(&self) -> Option<u32> {
        date_number(self.tag.rsplit('-').next()?)
    }
}

#[derive(Deserialize)]
struct Feed {
    schema: u32,
    repository: String,
    platforms: BTreeMap<String, String>,
    releases: BTreeMap<String, Release>,
    artwork: BTreeMap<String, Release>,
}
pub type Catalogue = BTreeMap<Kind, Release>;

fn parse(bytes: &[u8]) -> Result<Catalogue> {
    ensure!(bytes.len() as u64 <= LIMIT, "oversized update index");
    let mut feed: Feed = serde_json::from_slice(bytes)?;
    ensure!(
        feed.schema == 1 && feed.repository == REPO,
        "unexpected update index"
    );
    // Switch builds are distributed independently. Never compare to a desktop tag.
    let mut releases = BTreeMap::new();
    if let Some(tag) = feed.platforms.get("switch") {
        ensure!(
            tag.strip_prefix('v').and_then(version).is_some(),
            "invalid version"
        );
        let game = feed
            .releases
            .remove(tag)
            .context("missing Switch release")?;
        ensure!(game.tag == *tag, "mismatched Switch release");
        releases.insert(Kind::Game, game);
    }
    for (key, kind) in [("2x", Kind::Double), ("4x", Kind::Quad)] {
        if let Some(pack) = feed.artwork.remove(key) {
            ensure!(
                pack.tag
                    .strip_prefix(&format!("art-{key}-"))
                    .and_then(date_number)
                    .is_some()
                    && pack.parts > 0
                    && pack.bytes > 0,
                "invalid pack"
            );
            releases.insert(kind, pack);
        }
    }
    for release in releases.values_mut() {
        let published = chrono::DateTime::parse_from_rfc3339(&release.published_at)?;
        release.published_at = published
            .with_timezone(&Local)
            .format("%Y.%m.%d")
            .to_string();
        ensure!(
            release.notes.len() <= 8
                && release
                    .notes
                    .iter()
                    .all(|note| note.chars().count() <= 180 && !note.chars().any(char::is_control)),
            "invalid release notes"
        );
    }
    ensure!(!releases.is_empty(), "no applicable releases");
    Ok(releases)
}

pub fn check(path: &Path) -> Result<Catalogue> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    parse(&data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn index() -> String {
        json!({
            "schema": 1, "repository": REPO,
            "platforms": {"switch":"v2.10.0", "windows-x64":"v3.0.0"},
            "releases": {"v2.10.0":{"tag":"v2.10.0","published_at":"2026-12-14T10:13:14Z",
                "url":"https://example.invalid/other","notes":["调整设置"]}},
            "artwork": {"2x":{"tag":"art-2x-20261214", "version":"20261214",
                "published_at":"2026-12-14T02:52:48Z","parts":3,"bytes":5682413368u64}}
        })
        .to_string()
    }

    #[test]
    fn updates_switch_version_is_numeric() {
        let catalogue = parse(index().as_bytes()).unwrap();
        let game = &catalogue[&Kind::Game];
        assert!(game.newer_game("2.9.9"));
        assert!(!game.newer_game("2.10.0"));
        assert!(!game.newer_game("3.0.0"));
        assert_eq!(catalogue[&Kind::Double].pack_date(), Some(20261214));
        assert!(!catalogue.contains_key(&Kind::Quad));
    }

    #[test]
    fn updates_reject_invalid_or_unrelated_catalogues() {
        for (from, to) in [
            ("v2.10.0", "v2.10.0-rc1"),
            ("v2.10.0", "v2.10.0/../../other"),
            ("20261214", "20260229"),
            ("art-2x-", "art-4x-"),
            (REPO, "test/other"),
            ("调整设置", "第一行\\n第二行"),
        ] {
            assert!(parse(index().replace(from, to).as_bytes()).is_err(), "{to}");
        }
        assert!(parse(format!("{}{}", index(), " ".repeat(LIMIT as usize)).as_bytes()).is_err());
    }

    #[test]
    fn updates_sd_index_never_uses_desktop_builds() {
        let body = index().replace("switch", "linux-x86_64");
        let path =
            std::env::temp_dir().join(format!("clannad-switch-index-{}.json", std::process::id()));
        std::fs::write(&path, body).unwrap();
        let catalogue = check(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(!catalogue.contains_key(&Kind::Game));
        assert_eq!(catalogue[&Kind::Double].pack_date(), Some(20261214));
    }
}
