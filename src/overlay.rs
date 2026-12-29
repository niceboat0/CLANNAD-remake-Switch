//! Runtime content overlay manager and save-compatibility gate for hot updates.
//!
//! Bridges `clannad_update::content_pack::ContentOverlayStore` with the game's
//! story, direction, captions, gallery, music room, achievements, credits, and
//! texture caches, enforcing effective-timing boundaries and pre-activation
//! compatibility verification across all player saves.
use crate::{direction::Director, persistence, story::Engine};
use anyhow::{Context, Result, bail, ensure};
use clannad_update::{
    WorkId,
    content_pack::{
        ActiveContentState, ActiveEntry, ApplyReport, AssetKind, ContentGroup, ContentOverlayStore,
    },
    manifest::EffectiveTiming,
};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, RwLock},
};

#[derive(Default)]
struct WorkOverlay {
    root: Option<PathBuf>,
    state: ActiveContentState,
    /// Staged state waiting for a safe effective timing boundary (e.g. ReturnToTitle).
    staged_for_title: Option<ActiveContentState>,
    generation: u64,
    art_generation: u64,
    ui_generation: u64,
    story_generation: u64,
    rolled_back_on_boot: bool,
}

static INSTALL: Mutex<()> = Mutex::new(());

static REGISTRY: LazyLock<RwLock<HashMap<WorkId, WorkOverlay>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn default_content_root() -> Option<PathBuf> {
    #[cfg(target_os = "horizon")]
    {
        // Expansions and hot-updated content can be far larger than the console's
        // save data, so on the Switch they live on the SD card next to `data/`.
        return Some(PathBuf::from(crate::switch::SD_ROOT).join("content"));
    }
    #[cfg(not(target_os = "horizon"))]
    {
        let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")?;
        Some(dirs.data_local_dir().join("content"))
    }
}

/// Embedded main-story scripts, read from the data folder on the Switch instead of
/// being linked into the executable.
pub(crate) fn embedded_story() -> String {
    crate::bundled_text!("assets/story/opening.json")
        .map(|text| text.into_owned())
        .unwrap_or_default()
}

pub(crate) fn embedded_direction() -> String {
    crate::bundled_text!("assets/direction/opening.json")
        .map(|text| text.into_owned())
        .unwrap_or_default()
}

pub(crate) fn embedded_timeline_scenes() -> String {
    crate::bundled_text!("assets/story/timeline-scenes.json")
        .map(|text| text.into_owned())
        .unwrap_or_default()
}

fn store_for(work: &WorkId, override_root: Option<&Path>) -> Option<ContentOverlayStore> {
    let root = override_root
        .map(Path::to_path_buf)
        .or_else(default_content_root)?;
    Some(ContentOverlayStore::new(&root, work.clone()))
}

/// Initializes a work's content overlay at startup, running first-load rollback
/// recovery if the previous commit crashed before `confirm_healthy()`.
pub fn init_work(work: WorkId, content_root: Option<&Path>) -> Result<bool> {
    let Some(store) = store_for(&work, content_root) else {
        return Ok(false);
    };
    let _lock = INSTALL.lock().unwrap();
    let (mut state, rolled_back) = store.load_with_recovery()?;
    let staged = if state.awaiting_title {
        Some(std::mem::replace(&mut state, store.previous_verified()?))
    } else {
        None
    };
    let mut reg = REGISTRY.write().unwrap();
    let slot = reg.entry(work).or_default();
    slot.root = Some(
        content_root
            .map(Path::to_path_buf)
            .or_else(default_content_root)
            .unwrap(),
    );
    slot.state = state;
    slot.staged_for_title = staged;
    slot.generation += 1;
    slot.art_generation += 1;
    slot.ui_generation += 1;
    slot.story_generation += 1;
    slot.rolled_back_on_boot = rolled_back;
    Ok(rolled_back)
}

/// Arm rollback only when this expansion is actually about to be displayed.
pub fn begin_work_frame(work: &WorkId) -> Result<()> {
    if *work == WorkId::Main
        || !REGISTRY
            .read()
            .unwrap()
            .get(work)
            .is_some_and(|s| s.state.awaiting_work)
    {
        return Ok(());
    }
    let Ok(_guard) = INSTALL.try_lock() else {
        return Ok(());
    };
    let mut reg = REGISTRY.write().unwrap();
    if let Some(slot) = reg.get_mut(work)
        && slot.state.awaiting_work
        && slot.staged_for_title.is_none()
        && let Some(store) = store_for(work, slot.root.as_deref())
    {
        store.begin_activation(&slot.state)?;
        slot.state.awaiting_work = false;
    }
    Ok(())
}

pub fn confirm_healthy(work: &WorkId) {
    let Ok(_lock) = INSTALL.try_lock() else {
        return;
    };
    let root = REGISTRY
        .read()
        .unwrap()
        .get(work)
        .filter(|s| {
            s.state.pending_verify && !s.state.awaiting_work && s.staged_for_title.is_none()
        })
        .and_then(|s| s.root.clone());
    if let Some(root) = root
        && let Some(store) = store_for(work, Some(&root))
        && store.confirm_healthy().is_ok()
        && let Some(slot) = REGISTRY.write().unwrap().get_mut(work)
    {
        slot.state.pending_verify = false;
    }
}

pub fn generation(work: &WorkId) -> u64 {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map_or(0, |s| s.generation)
}

pub fn art_generation(work: &WorkId) -> u64 {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map_or(0, |s| s.art_generation)
}

pub fn ui_generation(work: &WorkId) -> u64 {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map_or(0, |s| s.ui_generation)
}

pub fn story_generation(work: &WorkId) -> u64 {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map_or(0, |s| s.story_generation)
}

pub fn has_pending_title_switch(work: &WorkId) -> bool {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .is_some_and(|s| s.staged_for_title.is_some())
}

/// Re-read saves at the actual transition, then construct the replacement
/// runtime before publishing any of its data to the running game.
pub fn activate_pending_on_title<T>(
    work: &WorkId,
    save_dir: &Path,
    prepare: impl FnOnce(&str, &str, &str) -> Result<T>,
) -> Result<Option<T>> {
    let Ok(_guard) = INSTALL.try_lock() else {
        return Ok(None);
    };
    let (root, mut next) = {
        let mut reg = REGISTRY.write().unwrap();
        let Some(slot) = reg.get_mut(work) else {
            return Ok(None);
        };
        let Some(next) = slot.staged_for_title.take() else {
            return Ok(None);
        };
        (slot.root.clone(), next)
    };
    let store = store_for(work, root.as_deref()).context("无法定位内容更新目录")?;
    let result = (|| -> Result<T> {
        let read = |name: &str, base: &str| -> Result<String> {
            Ok(match store.read_entry_bytes(&next, name)? {
                Some(bytes) => String::from_utf8(bytes)?,
                None => base.to_owned(),
            })
        };
        let story = read("assets/story/opening.json", &embedded_story())?;
        let direction = read("assets/direction/opening.json", &embedded_direction())?;
        let scenes = read("assets/story/timeline-scenes.json", &embedded_timeline_scenes())?;
        let gate = verify_saves_compatible(save_dir, &story, &direction)?;
        ensure!(gate.is_compatible(), "新增存档与更新不兼容，已保留原剧情");
        prepare(&story, &direction, &scenes)
    })();
    if let Err(e) = store.begin_activation(&next) {
        REGISTRY
            .write()
            .unwrap()
            .get_mut(work)
            .unwrap()
            .staged_for_title = Some(next);
        return Err(e);
    }
    let prepared = match result {
        Ok(v) => v,
        Err(e) => {
            store.load_with_recovery()?;
            return Err(e);
        }
    };
    next.awaiting_title = false;
    let mut reg = REGISTRY.write().unwrap();
    let slot = reg.get_mut(work).unwrap();
    slot.state = next;
    slot.generation += 1;
    slot.art_generation += 1;
    slot.ui_generation += 1;
    slot.story_generation += 1;
    Ok(Some(prepared))
}

pub fn installed_state(work: &WorkId) -> ActiveContentState {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map(|s| s.staged_for_title.as_ref().unwrap_or(&s.state).clone())
        .unwrap_or_default()
}

pub fn highest_revision(work: &WorkId) -> u32 {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map_or(0, |s| s.state.highest_revision)
}

pub fn entry_count(work: &WorkId) -> usize {
    REGISTRY
        .read()
        .unwrap()
        .get(work)
        .map_or(0, |s| s.state.entries.len())
}

pub fn standard_art_hash(work: &WorkId, canonical_path: &str) -> Option<String> {
    let reg = REGISTRY.read().unwrap();
    let slot = reg.get(work)?;
    let entry = slot.state.entries.get(canonical_path)?;
    Some(
        entry
            .source_sha256
            .clone()
            .unwrap_or_else(|| entry.sha256.clone()),
    )
}

pub fn entry(work: &WorkId, canonical_path: &str) -> Option<ActiveEntry> {
    REGISTRY
        .read()
        .unwrap()
        .get(work)?
        .state
        .entries
        .get(canonical_path)
        .cloned()
}

pub fn bytes(work: &WorkId, canonical_path: &str) -> Option<Vec<u8>> {
    let (root, state) = {
        let reg = REGISTRY.read().unwrap();
        let slot = reg.get(work)?;
        if !slot.state.entries.contains_key(canonical_path) {
            return None;
        }
        (slot.root.clone(), slot.state.clone())
    };
    let store = store_for(work, root.as_deref())?;
    store
        .read_entry_bytes(&state, canonical_path)
        .inspect_err(|e| eprintln!("内容覆盖层读取失败（已回退默认）{canonical_path}：{e}"))
        .ok()
        .flatten()
}

pub fn text(work: &WorkId, canonical_path: &str) -> Option<String> {
    let raw = bytes(work, canonical_path)?;
    String::from_utf8(raw)
        .inspect_err(|e| eprintln!("内容覆盖文本编码无效（已回退默认）{canonical_path}：{e}"))
        .ok()
}

pub fn text_or(work: &WorkId, canonical_path: &str, fallback: &str) -> String {
    text(work, canonical_path).unwrap_or_else(|| fallback.to_owned())
}

/// Active work's story JSON (overlay if applied, otherwise embedded).
pub fn main_story_json() -> String {
    text_or(&WorkId::Main, "assets/story/opening.json", &embedded_story())
}

/// Active work's direction JSON (overlay if applied, otherwise embedded).
pub fn main_direction_json() -> String {
    text_or(&WorkId::Main, "assets/direction/opening.json", &embedded_direction())
}

/// Result of running the pre-activation save-compatibility gate across all player saves.
#[derive(Debug, Default, Clone)]
pub struct SaveGateReport {
    pub checked_saves: usize,
    pub incompatible: Vec<(PathBuf, String)>,
}

impl SaveGateReport {
    pub fn is_compatible(&self) -> bool {
        self.incompatible.is_empty()
    }
}

/// Collects every existing save file for a story directory:
/// manual slots (`slot-*.json`), quick save (`quick.json`), resume (`resume.json`),
/// and branch auto-saves (`auto/*.json`).
pub fn collect_work_saves(story_save_dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if !story_save_dir.is_dir() {
        return files;
    }
    for fixed in ["resume.json", "quick.json"] {
        let p = story_save_dir.join(fixed);
        if p.is_file() {
            files.push(p);
        }
    }
    if let Ok(entries) = fs::read_dir(story_save_dir) {
        let mut slots: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n.starts_with("slot-") && n.ends_with(".json"))
            })
            .collect();
        slots.sort();
        files.extend(slots);
    }
    let auto_dir = story_save_dir.join("auto");
    if let Ok(entries) = fs::read_dir(&auto_dir) {
        let mut autos: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json"))
            .collect();
        autos.sort();
        files.extend(autos);
    }
    files
}

/// Dry-run verifies ALL player saves against candidate story & direction scripts.
///
/// Guarantees per UPDATE_SYSTEM.md §5:
/// - Covers manual saves, quick saves, resume saves, branch auto-saves, rollback
///   `direction_history`, and pending choices (`direction_pending`).
/// - Rejects any update that cannot restore a save to its exact original line & branch
///   (never resets the player back to chapter start).
pub fn verify_saves_compatible(
    story_save_dir: &Path,
    candidate_story_json: &str,
    candidate_direction_json: &str,
) -> Result<SaveGateReport> {
    let director = Director::parse(candidate_direction_json).context("候选演出脚本解析失败")?;
    verify_saves_with_director(story_save_dir, candidate_story_json, director)
}

pub(crate) fn verify_saves_with_director(
    story_save_dir: &Path,
    candidate_story_json: &str,
    director: Director,
) -> Result<SaveGateReport> {
    let mut engine = Engine::parse(candidate_story_json).context("候选剧情脚本解析失败")?;
    let node_ids: Vec<String> = engine.story.nodes.iter().map(|n| n.id.clone()).collect();
    director
        .validate_nodes(&node_ids)
        .context("候选演出脚本引用了不存在的剧情节点")?;

    let aliases: HashMap<String, String> = engine
        .story
        .node_aliases
        .keys()
        .filter_map(|alias| Some((alias.clone(), engine.node_by_id(alias)?.id.clone())))
        .collect();

    let save_paths = collect_work_saves(story_save_dir);
    let mut report = SaveGateReport::default();

    for path in save_paths {
        report.checked_saves += 1;
        let check: Result<()> = (|| {
            let (mut saved, _) = persistence::read_protected(&path)?;
            ensure!(saved.version == 1, "存档版本不兼容");
            ensure!(
                saved.story_id == engine.story.id,
                "存档所属作品 ID 变化（原 {}，新 {}）",
                saved.story_id,
                engine.story.id
            );

            let original_node = saved.node_id.clone();
            for id in std::iter::once(&mut saved.node_id).chain(&mut saved.history) {
                if let Some(canonical) = aliases.get(id) {
                    id.clone_from(canonical);
                }
            }
            // Verify story engine restores to exact target node (never silently jumping to start).
            engine
                .restore_position(&saved)
                .with_context(|| format!("无法还原至原台词节点 {original_node}"))?;
            ensure!(
                engine.node().id == saved.node_id,
                "还原后的节点与原位置不一致"
            );

            // Verify director current stage, rollback history, and pending choice state.
            let mut d = director.clone();
            if let Some(stage) = saved.direction.clone() {
                d.restore(stage, &saved.node_id)
                    .with_context(|| format!("演出状态无法迁移至原位置 {}", saved.node_id))?;
            } else {
                d.seek(&saved.node_id)?;
            }

            for (hist_node, stage) in saved.history.iter().zip(saved.direction_history.iter()) {
                let upgraded = d
                    .upgrade_snapshot(stage.clone())
                    .with_context(|| format!("回退历史节点 {hist_node} 演出快照无法迁移"))?;
                d.validate_snapshot(&upgraded, hist_node)
                    .with_context(|| format!("回退历史节点 {hist_node} 演出校验失败"))?;
            }

            if let Some(pending) = saved.direction_pending.clone() {
                let upgraded = d
                    .upgrade_snapshot(pending)
                    .context("待执行选择前的演出快照无法迁移")?;
                d.validate_snapshot(&upgraded, &saved.node_id)
                    .context("待执行选择状态校验失败")?;
            }

            // A visit is the last visited choice, frequently many lines
            // BEFORE saved.node_id. Older slots may have no local journal.
            if let Some((visit, Some(exit))) = saved.timeline_visit {
                let journal = story_save_dir
                    .join("timeline")
                    .join(format!("{visit:016x}.json"));
                if journal.is_file() {
                    #[derive(serde::Deserialize)]
                    struct Visit {
                        message: String,
                        options: Vec<String>,
                        stage: crate::direction::PlaybackSnapshot,
                    }
                    let old: Visit = serde_json::from_slice(&fs::read(journal)?)?;
                    ensure!(exit < old.options.len(), "存档时间线选项索引无效");
                    let id = aliases.get(&old.message).unwrap_or(&old.message);
                    d.restore(old.stage, id).context("时间线选项快照不兼容")?;
                    ensure!(exit < d.choice_options().len(), "新版剧情缺少原时间线选项");
                }
            }
            Ok(())
        })();

        if let Err(err) = check {
            report.incompatible.push((path, format!("{err:#}")));
        }
    }

    Ok(report)
}

/// Applies an unpacked v2 content pack for `work`, enforcing:
/// - Capability & version gating
/// - Atomic groups
/// - Full Save Compatibility Gate for story/direction/timeline updates
/// - Effective timing staging (immediate for art/UI/text; deferred until return-to-title for story/direction when in active gameplay!)
pub fn apply_content_pack(
    work: WorkId,
    content_root: Option<&Path>,
    story_save_dir: &Path,
    unpacked_dir: &Path,
    engine_version: &str,
    validate_asset: impl Fn(AssetKind, &str, &[u8]) -> Result<()>,
) -> Result<ApplyReport> {
    let _guard = INSTALL.lock().unwrap();
    let store = store_for(&work, content_root).context("无法定位内容更新目录")?;
    let report = store.apply_unpacked_pack(
        unpacked_dir,
        engine_version,
        |group: &ContentGroup,
         candidate_state: &ActiveContentState,
         payloads: &BTreeMap<String, Vec<u8>>| {
            // 1. Validate JSON schemas for structured UI/gallery/caption/audio/timeline files.
            ensure!(
                work == WorkId::Main
                    || group.effective_timing() < EffectiveTiming::ReturnToTitleAfterSaveCheck,
                "当前追加篇章不支持热切换剧情"
            );
            for op in &group.operations {
                use AssetKind::*;
                let canonical = match op.kind {
                    StoryScript => "assets/story/opening.json",
                    DirectionScript => "assets/direction/opening.json",
                    TimelineScenes => "assets/story/timeline-scenes.json",
                    Captions => "assets/story/native-captions.json",
                    AlbumCovers => "assets/story/album-covers.json",
                    CgGalleryPeople => "assets/cg-gallery/people.json",
                    CgGalleryCatalog => "assets/cg-gallery/catalog.json",
                    MusicRoomCatalog => "assets/audio/music-room.json",
                    AchievementCatalog => "assets/ui/achievements/catalog.json",
                    CreditsData => "assets/cinematics/true-credits/layout.json",
                    Checkpoints => "assets/story/checkpoints.json",
                    TimelineLayout => "assets/story/timeline-layout.json",
                    StandardArt | ArtQ98 | ArtThumbnail | UiAsset => op.path.as_str(),
                    _ => bail!("当前程序未接入此资源类型：{:?}", op.kind),
                };
                ensure!(op.path == canonical, "不支持的资源路径：{}", op.path);
                ensure!(
                    work == WorkId::Main || matches!(op.kind, StandardArt | ArtQ98),
                    "该资源不能应用于追加篇章"
                );
                if let Some(bytes) = payloads.get(&op.path) {
                    validate_asset(op.kind, &op.path, bytes)
                        .with_context(|| format!("资源内容无效：{}", op.path))?;
                    match op.kind {
                        CreditsData => crate::credits::validate_layout(bytes)?,
                        Captions => {
                            serde_json::from_slice::<HashMap<String, crate::captions::Caption>>(
                                bytes,
                            )?;
                        }
                        AlbumCovers => {
                            serde_json::from_slice::<HashMap<String, crate::captions::AlbumCover>>(
                                bytes,
                            )?;
                        }
                        AssetKind::CgGalleryCatalog
                        | AssetKind::CgGalleryPeople
                        | AssetKind::MusicRoomCatalog
                        | AssetKind::AchievementCatalog
                        | AssetKind::Checkpoints
                        | AssetKind::TimelineScenes
                        | AssetKind::TimelineLayout => {
                            let _: serde_json::Value = serde_json::from_slice(bytes)
                                .with_context(|| format!("JSON 格式无效：{}", op.path))?;
                        }
                        AssetKind::StandardArt
                        | AssetKind::ArtQ98
                        | AssetKind::ArtThumbnail
                        | AssetKind::UiAsset => {
                            image::load_from_memory(bytes)
                                .with_context(|| format!("图片无法解码：{}", op.path))?;
                        }
                        _ => {}
                    }
                }
            }

            // 2. If this group modifies story/direction/timeline progress, run the full Save Compatibility Gate!
            if group.requires_save_gate() {
                let story_str = if let Some(b) = payloads.get("assets/story/opening.json") {
                    String::from_utf8(b.clone()).context("剧情脚本 UTF-8 无效")?
                } else if let Some(b) =
                    store.read_entry_bytes(candidate_state, "assets/story/opening.json")?
                {
                    String::from_utf8(b)?
                } else if work == WorkId::Main {
                    embedded_story()
                } else {
                    bail!("缺少基准剧情脚本，无法执行旧档兼容检查");
                };

                let dir_str = if let Some(b) = payloads.get("assets/direction/opening.json") {
                    String::from_utf8(b.clone()).context("演出脚本 UTF-8 无效")?
                } else if let Some(b) =
                    store.read_entry_bytes(candidate_state, "assets/direction/opening.json")?
                {
                    String::from_utf8(b)?
                } else if work == WorkId::Main {
                    embedded_direction()
                } else {
                    bail!("缺少基准演出脚本，无法执行旧档兼容检查");
                };

                let gate = verify_saves_compatible(story_save_dir, &story_str, &dir_str)?;
                if !gate.is_compatible() {
                    let details: Vec<String> = gate
                        .incompatible
                        .iter()
                        .take(3)
                        .map(|(p, r)| {
                            format!(
                                "{}（{}）",
                                p.file_name().and_then(|s| s.to_str()).unwrap_or("存档"),
                                r
                            )
                        })
                        .collect();
                    bail!(
                        "旧档兼容检查未通过，已拦截本次剧情/演出更新（共 {} 份不兼容：{}）",
                        gate.incompatible.len(),
                        details.join("；")
                    );
                }
            }
            Ok(())
        },
    )?;

    // Reload registry according to effective timing!
    let next_state = store.load_readonly();
    let mut reg = REGISTRY.write().unwrap();
    let slot = reg.entry(work.clone()).or_default();
    slot.root = Some(
        content_root
            .map(Path::to_path_buf)
            .or_else(default_content_root)
            .unwrap(),
    );

    if report.needs_title_switch {
        slot.staged_for_title = Some(next_state);
    } else {
        slot.state = next_state;
        slot.staged_for_title = None;
        slot.generation += 1;
        // UI textures share the same GPU cache as in-scene artwork. A mixed
        // group can also delay a sprite until its caption or catalog is ready.
        slot.art_generation += 1;
        // Captions and album-cover caches also key off this generation.
        if report
            .applied_groups
            .iter()
            .any(|g| g.timing >= EffectiveTiming::NextViewOpen)
        {
            slot.ui_generation += 1;
        }
    }
    Ok(report)
}

/// Expose immutable snapshot for diagnostics and tests.
pub fn snapshot_arc(work: &WorkId) -> Arc<ActiveContentState> {
    Arc::new(
        REGISTRY
            .read()
            .unwrap()
            .get(work)
            .map(|s| s.state.clone())
            .unwrap_or_default(),
    )
}

/// Existing views may retain references to a published catalog. Publish
/// the epoch and reference together, never an epoch from another generation.
pub struct Reloadable<T: Send + Sync + 'static> {
    current: RwLock<Option<(u64, &'static T)>>,
    build: fn() -> T,
}

impl<T: Send + Sync + 'static> Reloadable<T> {
    pub const fn new(build: fn() -> T) -> Self {
        Self {
            current: RwLock::new(None),
            build,
        }
    }

    pub fn get(&self) -> &'static T {
        let cur = ui_generation(&WorkId::Main);
        if let Some((epoch, value)) = *self.current.read().unwrap()
            && epoch == cur
        {
            return value;
        }
        let mut current = self.current.write().unwrap();
        let cur = ui_generation(&WorkId::Main);
        if let Some((epoch, value)) = *current
            && epoch == cur
        {
            return value;
        }
        let value: &'static T = Box::leak(Box::new((self.build)()));
        *current = Some((cur, value));
        value
    }
}

impl<T: Send + Sync + 'static> std::ops::Deref for Reloadable<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        self.get()
    }
}

/// Reads an overlaid JSON string as `&'static str`, falling back to `embedded`.
pub fn static_json_or(work: &WorkId, canonical_path: &str, embedded: &'static str) -> &'static str {
    match text(work, canonical_path) {
        Some(custom) => Box::leak(custom.into_boxed_str()),
        None => embedded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clannad_update::{
        content_pack::{ContentOperation, ContentPackManifest, OperationKind},
        sha256_bytes,
    };

    fn temp_dir(label: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "clannad-overlay-gate-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn overlay_credits_reject_invalid_dimensions_and_incomplete_photo_lists() {
        let bytes = include_bytes!("../assets/cinematics/true-credits/layout.json");
        crate::credits::validate_layout(bytes).unwrap();
        let mut layout: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        layout["photos"][0]["mask_width"] = 0.into();
        assert!(crate::credits::validate_layout(&serde_json::to_vec(&layout).unwrap()).is_err());
        assert!(crate::credits::validate_layout(br#"{"photos":[]}"#).is_err());
    }

    #[test]
    fn save_gate_accepts_compatible_direction_tweak_and_blocks_incompatible_story_break() {
        let root = temp_dir("gate");
        let save_dir = root.join("saves");
        fs::create_dir_all(save_dir.join("auto")).unwrap();

        let base_story = embedded_story();
        let base_dir = embedded_direction();
        let mut engine = Engine::parse(&base_story).unwrap();
        let mut director = Director::parse(&base_dir).unwrap();

        // Advance to an opening dialogue line and save across normal slot, quick, resume, and branch auto!
        engine.visit("hill.question").unwrap();
        director.seek("hill.question").unwrap();
        let mut snap = engine.snapshot();
        snap.direction = Some(director.snapshot());
        snap.direction_history = vec![director.snapshot()];
        snap.history = vec!["hill.question".into()];
        snap.direction_pending = Some(director.snapshot());
        // Prior choice points to the last branch, not this dialogue node.
        snap.timeline_visit = Some((100, Some(1)));

        for name in [
            "slot-1.json",
            "quick.json",
            "resume.json",
            "auto/branch-01.json",
        ] {
            persistence::write_protected(&save_dir.join(name), &snap).unwrap();
        }

        // Case 1: Compatible caption/metadata tweak (same direction timeline) -> PASSES all 4 saves!
        let ok_report = verify_saves_compatible(&save_dir, &base_story, &base_dir).unwrap();
        assert_eq!(ok_report.checked_saves, 4);
        assert!(ok_report.is_compatible());

        // Case 2: Incompatible story/direction pack that removes `hill.question` -> BLOCKED safely!
        let broken_story = serde_json::json!({
            "id": engine.story.id,
            "title": "CLANNAD",
            "start": "prologue.1000160",
            "preview": "prologue.1000160",
            "nodes": [
                {"id": "prologue.1000160", "text": "only one node"}
            ]
        })
        .to_string();
        let broken_dir = serde_json::json!({
            "steps": [{"kind": "message", "node_id": "prologue.1000160"}]
        })
        .to_string();

        let bad_report = verify_saves_compatible(&save_dir, &broken_story, &broken_dir).unwrap();
        assert_eq!(bad_report.checked_saves, 4);
        assert!(!bad_report.is_compatible());
        assert_eq!(bad_report.incompatible.len(), 4);

        // Apply via apply_content_pack: incompatible story group is safely blocked!
        let pack_dir = root.join("bad_pack");
        fs::create_dir_all(pack_dir.join("assets/story")).unwrap();
        fs::create_dir_all(pack_dir.join("assets/direction")).unwrap();
        fs::write(pack_dir.join("assets/story/opening.json"), &broken_story).unwrap();
        fs::write(pack_dir.join("assets/direction/opening.json"), &broken_dir).unwrap();
        let manifest = ContentPackManifest {
            schema: 1,
            work: WorkId::Main,
            revision: 99,
            min_engine_version: "2.2.0".into(),
            max_engine_version: None,
            required_capabilities: vec!["overlay_story_v1".into(), "overlay_direction_v1".into()],
            groups: vec![ContentGroup {
                id: "breaking-story".into(),
                description: "不兼容的剧情改动".into(),
                operations: vec![
                    ContentOperation {
                        op: OperationKind::Replace,
                        kind: AssetKind::StoryScript,
                        path: "assets/story/opening.json".into(),
                        sha256: Some(sha256_bytes(broken_story.as_bytes())),
                        source_sha256: None,
                        art_meta: None,
                        effective_timing: None,
                    },
                    ContentOperation {
                        op: OperationKind::Replace,
                        kind: AssetKind::DirectionScript,
                        path: "assets/direction/opening.json".into(),
                        sha256: Some(sha256_bytes(broken_dir.as_bytes())),
                        source_sha256: None,
                        art_meta: None,
                        effective_timing: None,
                    },
                ],
            }],
        };
        fs::write(
            pack_dir.join("content.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        let err = apply_content_pack(
            WorkId::Main,
            Some(&root.join("content")),
            &save_dir,
            &pack_dir,
            "2.2.1",
            |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert!(err.to_string().contains("旧档兼容检查未通过"));
        // Original saves MUST remain completely untouched!
        let (reloaded, _) = persistence::read_protected(&save_dir.join("slot-1.json")).unwrap();
        assert_eq!(reloaded.node_id, "hill.question");

        let _ = fs::remove_dir_all(root);
    }
}
