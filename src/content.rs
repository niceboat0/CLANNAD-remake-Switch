//! Optional local content bundle. Playback remains in the shared Story/Director runtime.
mod expressions;
mod q98;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format_version: u32,
    id: String,
    title: String,
    story: PathBuf,
    direction: PathBuf,
    timeline_scenes: PathBuf,
    music_loops: PathBuf,
    art: Vec<Artwork>,
    #[serde(default)]
    captions: HashMap<String, crate::captions::Caption>,
    #[serde(default)]
    voices: HashMap<String, PathBuf>,
    #[serde(default)]
    effects: HashMap<String, PathBuf>,
    #[serde(default)]
    music: HashMap<String, PathBuf>,
    opening: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artwork {
    resource: String,
    path: PathBuf,
    size: [f32; 2],
    sprite_rect: [f32; 4],
}

/// Game media stays in the installation. Only the selected dialogue is read.
pub trait Voices: Send + Sync {
    fn file(&self, id: &str) -> Option<&Path>;
    fn read(&self, id: &str) -> Result<Vec<u8>>;
}

pub struct Player {
    pub original: PathBuf,
    pub remake: PathBuf,
    pub voices: Box<dyn Voices>,
    pub japanese: bool,
}

#[derive(Debug, Deserialize)]
pub struct MusicSpec {
    pub theme: String,
    pub resource: String,
    pub asset: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub frame_count: usize,
    pub start_frame: usize,
    pub end_frame: usize,
    pub loop_frame: usize,
}

pub struct Content {
    pub id: String,
    pub title: String,
    pub root: PathBuf,
    pub story: String,
    pub direction: String,
    scenes: RwLock<Arc<SceneIndex>>,
    pub tracks: Vec<MusicSpec>,
    pub art: Vec<crate::assets::Art>,
    /// Hash and dimensions of the authored source, independent of its display encoding.
    pub art_sources: HashMap<usize, (String, [u32; 2])>,
    /// Shipped Q98 WebP digest -> authored PNG source digest, for HD pack matching.
    display_hashes: HashMap<String, String>,
    expressions: expressions::Layers,
    pub captions: HashMap<String, crate::captions::Caption>,
    pub opening: Vec<(usize, &'static [u8])>,
    voices: Box<dyn Voices>,
    pub japanese: bool,
    effects: HashMap<String, &'static [u8]>,
    music: HashMap<String, &'static [u8]>,
    pub audio_sources: HashMap<String, String>,
}

pub const TOMOYO_OPENING_FRAMES: usize = 5167;
pub const WORK_ID: &str = "tomoyo-after-june-28-after-08";
pub const HIKARI_WORK_ID: &str = "clannad-hikari-mimamoru-sakamichi-de";
static BOOK: OnceLock<Content> = OnceLock::new();
static EXTRA_BOOKS: std::sync::LazyLock<
    std::sync::RwLock<HashMap<clannad_update::WorkId, std::sync::Arc<Content>>>,
> = std::sync::LazyLock::new(|| std::sync::RwLock::new(HashMap::new()));
thread_local! {
    // Each playback/restore worker belongs to one work. No process-wide
    // toggle that can redirect an in-flight CLANNAD request to another work.
    static ACTIVE_WORK: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn work_to_code(work: &clannad_update::WorkId) -> u8 {
    match work {
        clannad_update::WorkId::Main => 0,
        clannad_update::WorkId::TomoyoAfter => 1,
        clannad_update::WorkId::Hikari => 2,
    }
}

fn code_to_work(code: u8) -> clannad_update::WorkId {
    match code {
        1 => clannad_update::WorkId::TomoyoAfter,
        2 => clannad_update::WorkId::Hikari,
        _ => clannad_update::WorkId::Main,
    }
}

pub fn select(after: bool) {
    ACTIVE_WORK.set(if after { 1 } else { 0 });
}

pub fn select_work(work: &clannad_update::WorkId) {
    ACTIVE_WORK.set(work_to_code(work));
}

pub fn active_work() -> clannad_update::WorkId {
    code_to_work(ACTIVE_WORK.get())
}

pub fn active() -> Option<&'static Content> {
    (ACTIVE_WORK.get() == 1).then(|| BOOK.get()).flatten()
}

pub fn installed() -> Option<&'static Content> {
    BOOK.get()
}

pub fn register_extra(work: clannad_update::WorkId, content: Content) {
    EXTRA_BOOKS
        .write()
        .unwrap()
        .insert(work, std::sync::Arc::new(content));
}

pub fn unload_extra(work: &clannad_update::WorkId) {
    EXTRA_BOOKS.write().unwrap().remove(work);
}

pub fn extra_loaded(work: &clannad_update::WorkId) -> Option<std::sync::Arc<Content>> {
    EXTRA_BOOKS.read().unwrap().get(work).cloned()
}

fn local(root: &Path, name: &Path) -> Result<PathBuf> {
    ensure!(
        name.components()
            .all(|c| matches!(c, std::path::Component::Normal(_))),
        "外传资源路径无效"
    );
    let file = root
        .join(name)
        .canonicalize()
        .with_context(|| format!("缺少外传资源 {}", name.display()))?;
    ensure!(
        file.starts_with(root) && file.is_file(),
        "外传资源不在所选目录内"
    );
    Ok(file)
}

/// Resolve the pose before scaling for either the stage or timeline previews.
pub fn decode_texture(index: usize, bytes: &[u8]) -> Result<image::DynamicImage> {
    match installed() {
        Some(content) => content.expressions.decode(index, bytes),
        None => Ok(image::load_from_memory(bytes)?),
    }
}

fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn read_text(root: &Path, path: &Path) -> Result<String> {
    fs::read_to_string(local(root, path)?)
        .with_context(|| format!("Cannot read content file {}", root.join(path).display()))
}

// A bundle is installed once for the process lifetime. Shared render/audio APIs
// use static slices, so retain the loaded bytes for that same lifetime.
fn retained_bytes(path: &Path) -> Result<&'static [u8]> {
    let bytes =
        fs::read(path).with_context(|| format!("Missing content asset {}", path.display()))?;
    ensure!(!bytes.is_empty(), "Empty content asset {}", path.display());
    Ok(Box::leak(bytes.into_boxed_slice()))
}

// Validate the authored edition before activation, without loading original media or
// retaining renderer resources. Normal playback still requires a verified player install.
pub fn verify_tomoyo_edition(
    remake: &Path,
    bound: &Path,
    layout: serde_json::Value,
    save_dir: &Path,
) -> Result<()> {
    let manifest: Manifest = serde_json::from_value(layout)?;
    ensure!(
        manifest.format_version == 1
            && manifest.id == WORK_ID
            && !manifest.title.trim().is_empty()
            && manifest.story == Path::new("edition/story.json")
            && manifest.direction == Path::new("edition/direction.json")
            && manifest.timeline_scenes == Path::new("scenes.json")
            && manifest.music_loops == Path::new("edition/music-loops.json")
            && manifest.opening.as_deref() == Some(Path::new("opening/op00.mjpg")),
        "智代 After 资源索引与当前程序不匹配"
    );
    let story = read_text(bound, &manifest.story)?;
    let direction = read_text(bound, &manifest.direction)?;
    validate_index(
        &manifest,
        &story,
        read_text(remake, &manifest.timeline_scenes)?,
        &read_text(bound, &manifest.music_loops)?,
    )?;
    use crate::direction::{Bindings, Director, EditionResources};
    let resources = EditionResources {
        art: manifest
            .art
            .iter()
            .map(|a| a.resource.to_ascii_uppercase())
            .collect(),
        captions: manifest.captions.keys().cloned().collect(),
        music: manifest.music.keys().cloned().collect(),
        effects: manifest.effects.keys().cloned().collect(),
        opening_ms: (TOMOYO_OPENING_FRAMES as u64 * 1000 + 15) / 30,
    };
    let director =
        Director::parse_with_bindings(&direction, Bindings(Some(std::sync::Arc::new(resources))))
            .context("候选演出脚本解析失败")?;
    let report = crate::overlay::verify_saves_with_director(save_dir, &story, director)?;
    ensure!(
        report.is_compatible(),
        "此次更新无法恢复已有存档，已保留原篇章"
    );
    q98::load(remake, &manifest.art, false)?;
    Ok(())
}

// The UI, archive and journal share one edition. Reload this small index at
// work entry without retaining another copy of the original media or script.
pub struct SceneIndex {
    pub raw: String,
    pub titles: HashMap<String, String>,
}

impl SceneIndex {
    fn parse(raw: String) -> Result<Self> {
        #[derive(Deserialize)]
        struct Catalog {
            scenes: Vec<Section>,
        }
        #[derive(Deserialize)]
        struct Section {
            entry_message: String,
            title: String,
            date: String,
        }
        let catalog: Catalog = serde_json::from_str(&raw).context("篇章时间线目录无效")?;
        ensure!(!catalog.scenes.is_empty(), "篇章时间线目录为空");
        let mut titles = HashMap::new();
        for section in catalog.scenes {
            ensure!(
                !section.date.trim().is_empty()
                    && !section.title.trim().is_empty()
                    && section.title.chars().count() <= 100
                    && titles
                        .insert(section.entry_message, section.title)
                        .is_none(),
                "时间线场景无效或重复"
            );
        }
        Ok(Self { raw, titles })
    }
}

fn validate_index(
    manifest: &Manifest,
    story: &str,
    timeline_scenes: String,
    music_loops: &str,
) -> Result<(SceneIndex, Vec<MusicSpec>)> {
    let scenes = SceneIndex::parse(timeline_scenes)?;
    let mut seen = HashSet::new();
    #[derive(Deserialize)]
    struct MusicCatalog {
        tracks: Vec<MusicSpec>,
    }
    let MusicCatalog { tracks } = serde_json::from_str(music_loops).context("外传音乐索引无效")?;
    let mut themes = HashSet::new();
    ensure!(
        !tracks.is_empty()
            && tracks.len() == manifest.music.len()
            && tracks.iter().all(|s| s.theme == s.resource
                && manifest.music.contains_key(&s.theme)
                && themes.insert(&s.theme)
                && s.sample_rate > 0
                && s.channels > 0
                && s.start_frame <= s.loop_frame
                && s.loop_frame < s.end_frame
                && s.end_frame <= s.frame_count),
        "外传音乐索引不完整"
    );
    ensure!(
        manifest.opening.is_some() && manifest.music.contains_key("OP00"),
        "缺少外传片头"
    );
    for entry in &manifest.art {
        ensure!(
            identifier(&entry.resource) && seen.insert(entry.resource.to_ascii_uppercase()),
            "无效的外传图片编号"
        );
    }
    ensure!(
        seen.contains("BG005Y") && seen.contains("CG19"),
        "缺少外传标题或尾声美术"
    );
    let engine = crate::story::Engine::parse(story)?;
    ensure!(
        engine.story.id == WORK_ID
            && engine.story.start == "ta0628.e000086"
            && engine.node_by_id("ta5007.e003822").is_some(),
        "智代 After 剧情不完整"
    );
    for node in &engine.story.nodes {
        if let Some(voice) = &node.voice {
            ensure!(
                manifest.voices.contains_key(voice),
                "Missing content voice {voice}"
            );
        }
        for resource in node
            .portraits
            .iter()
            .chain(std::iter::once(&node.background))
        {
            ensure!(
                resource.is_empty()
                    || ["KURO", "SIRO", "AKA"].contains(&resource.as_str())
                    || seen.contains(&resource.to_ascii_uppercase()),
                "Missing content artwork {resource}"
            );
        }
    }
    for message in scenes.titles.keys() {
        ensure!(
            engine.node_by_id(message).is_some(),
            "篇章时间线引用了无效的节点 {message}"
        );
    }
    Ok((scenes, tracks))
}

impl Content {
    fn read(root: &Path, texture_base: usize, player: Player) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("Content directory does not exist: {}", root.display()))?;
        let manifest: Manifest =
            serde_json::from_str(&read_text(&root, Path::new("manifest.json"))?)
                .context("Invalid content manifest")?;
        ensure!(
            manifest.format_version == 1,
            "Unsupported content manifest version"
        );
        ensure!(manifest.id == WORK_ID, "请选择《智代 After》完整篇资源");
        let mut display = q98::load(&player.remake, &manifest.art, true)?;
        for entry in manifest.art.iter().filter(|a| !a.path.starts_with("art")) {
            ensure!(
                entry.path == Path::new("images").join(format!("{}.png", entry.resource))
                    && identifier(&entry.resource),
                "无效的玩家图片路径"
            );
            local(&root, &entry.path)?;
        }
        // Reject missing resources before reserving any stable texture handles.
        for path in manifest
            .music
            .values()
            .chain(manifest.effects.values())
            .chain(manifest.opening.iter())
        {
            local(&root, path)?;
        }
        ensure!(!manifest.title.trim().is_empty(), "Missing content title");
        let story = read_text(&root, &manifest.story)?;
        let direction = read_text(&root, &manifest.direction)?;
        let (scenes, tracks) = validate_index(
            &manifest,
            &story,
            read_text(&player.remake, &manifest.timeline_scenes)?,
            &read_text(&root, &manifest.music_loops)?,
        )?;
        let mut art = Vec::new();
        let mut art_sources = HashMap::new();
        let mut display_hashes = HashMap::new();
        for entry in manifest.art {
            ensure!(
                entry.size.iter().all(|v| v.is_finite() && *v > 0.)
                    && entry.sprite_rect.iter().all(|v| v.is_finite())
                    && entry.sprite_rect[2] > 0.
                    && entry.sprite_rect[3] > 0.,
                "Invalid content artwork layout {}",
                entry.resource
            );
            let texture = texture_base
                .checked_add(art.len())
                .context("Too many content textures")?;
            // Keep the portable PNG source key for HD packs, expressions and editing.
            // The actual installed remake files are exclusively 2x WebP.
            let (key, bytes) = if entry.path.starts_with("art") {
                let file = display
                    .remove(&entry.resource)
                    .context("缺少外传 Q98 素材")?;
                art_sources.insert(texture, (file.hash.clone(), file.size));
                display_hashes.insert(file.display_hash.clone(), file.hash);
                (
                    Path::new("assets/tomoyo-after").join(&entry.path),
                    file.data.leak() as &'static [u8],
                )
            } else {
                let data = retained_bytes(&local(&root, &entry.path)?)?;
                (entry.path, data)
            };
            art.push(crate::assets::Art {
                resource: Box::leak(entry.resource.into_boxed_str()),
                texture,
                path: Box::leak(key.to_string_lossy().replace('\\', "/").into_boxed_str()),
                // Content artwork is always retained in memory: it comes from the expansion
                // pack, never from the Switch asset banks.
                bytes: Some(crate::asset_data::embedded(bytes)),
                size: entry.size,
                sprite_rect: entry.sprite_rect,
            });
        }
        let expressions = expressions::Layers::bind(&mut art)?;
        let mut audio_sources = HashMap::new();
        let mut index_audio =
            |entries: HashMap<String, PathBuf>| -> Result<HashMap<String, PathBuf>> {
                entries
                    .into_iter()
                    .map(|(id, path)| {
                        ensure!(identifier(&id), "Invalid content audio identifier {id}");
                        let path = local(&root, &path)?;
                        let info = path.metadata()?;
                        ensure!(info.is_file() && info.len() > 0, "Invalid audio {id}");
                        audio_sources.insert(id.clone(), path.display().to_string());
                        Ok((id, path))
                    })
                    .collect()
            };
        let mut load_audio = |entries| -> Result<HashMap<_, _>> {
            index_audio(entries)?
                .into_iter()
                .map(|(id, path)| Ok((id, retained_bytes(&path)?)))
                .collect()
        };
        let effects = load_audio(manifest.effects)?;
        let music = load_audio(manifest.music)?;
        for id in manifest.voices.keys() {
            let file = player
                .voices
                .file(id)
                .with_context(|| format!("外传语音缺失 {id}"))?;
            audio_sources.insert(id.clone(), file.display().to_string());
        }
        let mut opening = Vec::new();
        if let Some(path) = manifest.opening {
            ensure!(music.contains_key("OP00"), "Opening has no audio");
            let sizes = read_text(&root, &path.with_extension("sizes"))?;
            let mut bank = retained_bytes(&local(&root, &path)?)?;
            for line in sizes.lines() {
                let size = line
                    .trim()
                    .parse::<usize>()
                    .context("Invalid OP00 frame size")?;
                let (jpeg, rest) = bank
                    .split_at_checked(size)
                    .context("Truncated OP00 frame")?;
                ensure!(
                    jpeg.starts_with(&[0xff, 0xd8]) && jpeg.ends_with(&[0xff, 0xd9]),
                    "Malformed OP00 frame {}",
                    opening.len()
                );
                let texture = texture_base
                    .checked_add(art.len() + opening.len())
                    .context("Too many opening frames")?;
                opening.push((texture, jpeg));
                bank = rest;
            }
            ensure!(
                bank.is_empty() && !opening.is_empty(),
                "OP00 index does not match video"
            );
        }
        Ok(Self {
            id: manifest.id,
            captions: manifest.captions,
            title: manifest.title,
            root: player.original,
            story,
            direction,
            scenes: RwLock::new(Arc::new(scenes)),
            tracks,
            art,
            expressions,
            art_sources,
            display_hashes,
            opening,
            voices: player.voices,
            japanese: player.japanese,
            effects,
            music,
            audio_sources,
        })
    }

    /// Authored PNG digest for a shipped Q98 WebP digest, when this edition knows it.
    pub fn display_source_hash(&self, display_sha256: &str) -> Option<&str> {
        self.display_hashes.get(display_sha256).map(String::as_str)
    }

    pub fn scene_index(&self) -> Arc<SceneIndex> {
        self.scenes.read().unwrap().clone()
    }

    pub fn reload_scenes(&self, remake: &Path) -> Result<()> {
        let raw = read_text(remake, Path::new("scenes.json"))?;
        if self.scene_index().raw != raw {
            let scenes = SceneIndex::parse(raw)?;
            *self.scenes.write().unwrap() = Arc::new(scenes);
        }
        Ok(())
    }

    pub fn artwork(&self, resource: &str) -> Option<&crate::assets::Art> {
        self.art
            .iter()
            .find(|a| a.resource.eq_ignore_ascii_case(resource))
    }
    pub fn has_voice(&self, id: &str) -> bool {
        self.voices.file(id).is_some()
    }
    pub fn voice(&self, id: &str) -> Option<Vec<u8>> {
        self.voices
            .read(id)
            .map_err(|e| eprintln!("Voice {id}: {e:#}"))
            .ok()
    }
    pub fn effect(&self, id: &str) -> Option<&'static [u8]> {
        self.effects.get(id).copied()
    }
    pub fn music(&self, id: &str) -> Option<&'static [u8]> {
        self.music.get(id).copied()
    }
    pub fn music_key(&self, id: &str) -> Option<&str> {
        self.music.get_key_value(id).map(|(key, _)| key.as_str())
    }
}

pub fn install(root: &Path, texture_base: usize, player: Player) -> Result<()> {
    if let Some(book) = installed() {
        ensure!(book.root == player.original, "请重启后再更换外传资源目录");
        return Ok(());
    }
    let content = Content::read(root, texture_base, player)?;
    BOOK.set(content)
        .map_err(|_| anyhow::anyhow!("资源已载入"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifiers_cannot_be_save_directory_paths() {
        for bad in ["", "../main", "/tmp/save", "work/name", "work.name"] {
            assert!(!super::identifier(bad));
        }
        assert!(super::identifier("tomoyo-after-chapter-one"));
    }
}
