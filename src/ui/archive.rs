//! Read the current save page on entry or on page turn, then draw cached cards.
//!
//! The Switch reads saves on a background worker (`prefetch`): the page is drawn at once from
//! what is already known, with placeholders for slots still being read, and the scan starts
//! while the title is up so the page Load opens on is usually ready before it is asked for.
mod prefetch;
use super::*;
use crate::render::{Quad, TextStyle};
use chrono::{DateTime, Local};
use clannad_remake::story::{Node, Snapshot};
use glyphon::Weight;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;
use winit::keyboard::{Key, NamedKey};

const PAGES: usize = 10;
const SLOTS_PER_PAGE: usize = 8;
const COLUMNS: usize = 4;
const MANUAL_SLOTS: std::ops::RangeInclusive<usize> = 1..=PAGES * SLOTS_PER_PAGE;
const PAGE_RAIL: Rect = [748., 107., 432., 44.];
/// Full-screen layout (Switch): the rail keeps 56x52 touch targets.
const FULL_PAGE_RAIL: Rect = [680., 43., 560., 52.];
const SCREEN: Rect = [0., 0., 1280., 720.];
/// A selected slot grows from its picture to the whole screen before it is saved or loaded.
const ZOOM_OUT_MS: f32 = 300.;
/// After saving, the picture settles back into its (now updated) slot.
const ZOOM_BACK_MS: f32 = 260.;
/// A load holds the full-screen picture at most this long for its art, music and snapshot.
const ZOOM_HOLD_MAX_MS: f32 = 1500.;
/// Full-size art fades in over the thumbnail picture this fast once it is decoded.
const SHARPEN_MS: f32 = 160.;

fn probe(stage: impl FnOnce() -> String) {
    if clannad_remake::archive_probe::active() {
        clannad_remake::archive_probe::mark(&stage());
    }
}

/// The press that opens the save page starts a probe section (Switch log only).
pub(super) fn probe_press(action: &Action, story_loading: bool) {
    let label = match action {
        Action::Open(View::Load) => "打开读取页",
        Action::Open(View::Save) => "打开存档页",
        _ => return,
    };
    clannad_remake::archive_probe::begin(label);
    clannad_remake::archive_probe::mark(if story_loading {
        "收到按键（剧本仍在后台解析）"
    } else {
        "收到按键"
    });
}

fn picture_textures(picture: &[Quad]) -> Vec<usize> {
    let mut textures = Vec::new();
    for q in picture {
        if q.texture != 0 && !textures.contains(&q.texture) {
            textures.push(q.texture);
        }
    }
    textures
}

fn zoom_out_ms() -> f32 {
    // The reference slot grows to the screen in about 300 ms. On the Switch that
    // read as a snap, so the same ease runs long enough to see the picture arrive.
    super::motion::paced(ZOOM_OUT_MS, 560.)
}
fn zoom_back_ms() -> f32 {
    super::motion::paced(ZOOM_BACK_MS, 280.)
}

fn rail(full: bool) -> Rect {
    if full { FULL_PAGE_RAIL } else { PAGE_RAIL }
}

fn page_button(full: bool, page: usize) -> Rect {
    let [x, y, w, h] = rail(full);
    let width = w / PAGES as f32;
    [x + page as f32 * width, y, width, h]
}

/// Vertical offsets inside a card, for the windowed and the full-screen layout.
struct CardMetrics {
    picture: f32,
    date: f32,
    date_size: f32,
    title: f32,
    title_size: f32,
    body: f32,
    body_size: f32,
    rule: f32,
    time: f32,
    time_size: f32,
}

fn card_metrics(full: bool) -> CardMetrics {
    if full {
        // 283 x 159 is 16:9, so a card picture maps linearly onto the screen for the zoom.
        CardMetrics {
            picture: 159.,
            date: 121.,
            date_size: 25.,
            title: 168.,
            title_size: 21.,
            body: 202.,
            body_size: 16.,
            rule: 234.,
            time: 239.,
            time_size: 14.,
        }
    } else {
        CardMetrics {
            picture: 107.,
            date: 68.,
            date_size: 24.,
            title: 114.,
            title_size: 20.,
            body: 147.,
            body_size: 15.,
            rule: 177.,
            time: 183.,
            time_size: 13.,
        }
    }
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Draw full-screen picture quads inside `rect`.
fn place_picture(f: &mut Frame, picture: &[Quad], [x, y, w, h]: Rect) {
    let (sx, sy) = (w / 1280., h / 720.);
    for q in picture {
        let mut q = q.clone();
        let [qx, qy, qw, qh] = q.rect;
        q.rect = [x + qx * sx, y + qy * sy, qw * sx, qh * sy];
        q.pivot = [x + q.pivot[0] * sx, y + q.pivot[1] * sy];
        f.quads.push(q);
    }
}

/// On the Switch, previews decode off the render thread into the small thumbnail cache.
/// Full-size art decoded synchronously for eight cards at once froze page turns.
fn mark_thumbnails(quads: &mut [Quad]) {
    if cfg!(target_os = "horizon") {
        for q in quads {
            q.thumbnail = q.texture != 0;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ZoomPhase {
    Out,
    /// Load, Switch: full screen, waiting (briefly) for the full-size art, the music and the
    /// parsed save, so the scene appears sharp and with its sound in one step.
    Hold,
    Back,
}

struct Zoom {
    slot: usize,
    saving: bool,
    from: Rect,
    picture: Vec<Quad>,
    /// Dialogue laid out on the full screen, scaled with the picture.
    lines: Vec<crate::render::Text>,
    phase: ZoomPhase,
    elapsed: f32,
    /// Background load (Switch): the textures decoding at full size for this picture, the same
    /// picture drawn from them, and the zoom time at which they were all resident.
    textures: Vec<usize>,
    sharp: Vec<Quad>,
    sharp_at: Option<f32>,
    /// Time since the zoom started, across phases.
    total: f32,
    /// The dialogue box quads, drawn above `sharp` (the windowed path keeps them in `picture`).
    band: Vec<Quad>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum ZoomDone {
    Save(usize),
    Load(usize),
}

#[derive(Deserialize)]
struct Section {
    title: String,
    date: String,
    entry_message: String,
}

struct Card {
    picture: Vec<Quad>,
    /// The same scene laid out on the whole screen, for the zoom.
    full: Vec<Quad>,
    date: String,
    title: String,
    line: String,
    saved_at: String,
}

#[derive(Default)]
enum Slot {
    #[default]
    Empty,
    Unavailable,
    /// Being read in the background (or waiting for the story): drawn as a placeholder.
    Pending,
    Saved(Card),
}

#[derive(Default)]
pub(super) struct Archive {
    sections: HashMap<String, BTreeMap<u32, Section>>,
    page: usize,
    slots: [Slot; SLOTS_PER_PAGE],
    marker: settings_design::ValueMotion,
    page_hover: [f32; PAGES],
    quick: bool,
    selection: Option<usize>,
    last_click: Option<(usize, Instant, (f32, f32))>,
    /// Full-screen layout and zoom (on by default on the Switch).
    fullscreen: bool,
    zoom: Option<Zoom>,
    /// Slot waiting for an overwrite confirmation. Empty slots never set this.
    confirm: Option<usize>,
    confirm_accept: bool,
    /// Cards of pages already read during this visit, so turning back reads nothing.
    cards: HashMap<usize, Slot>,
    /// `saved_at` of each manual slot by (length, modified time): reopening Load no longer
    /// reads and parses all 80 save files to find the newest one.
    stamps: HashMap<usize, (u64, Option<std::time::SystemTime>, Option<u64>)>,
    /// Switch: saves are read on the `prefetch` worker; the page never waits for a file.
    background: bool,
    worker: Option<prefetch::Worker>,
    /// Card fields of each slot by file stamp, from the worker. `None`: present but unreadable.
    meta: HashMap<usize, (prefetch::Stamp, Option<Box<prefetch::Light>>)>,
    /// Slots in the save directory as of the latest listing.
    present: Option<std::collections::HashSet<usize>>,
    scanning: bool,
    scanned: bool,
    /// Load opened before the newest slot was known: turn to it when the scan ends, unless
    /// the player has moved first.
    follow_newest: bool,
    /// The page opened while the story was still parsing; its cards wait for it.
    waiting_story: bool,
    /// The whole snapshot of the slot being loaded, parsed during the zoom.
    full_requested: Option<usize>,
    full_snapshot: Option<(usize, Result<Snapshot, String>)>,
    /// Cards of the page Load opens on were built (and their thumbnails queued) on the title.
    warmed: bool,
}

impl Archive {
    pub(super) fn new(engine: &Engine) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        struct Catalog {
            scenes: Vec<Section>,
        }
        let catalog: Catalog =
            serde_json::from_str(include_str!("../../assets/story/timeline-scenes.json"))?;
        let mut archive = Self {
            fullscreen: cfg!(target_os = "horizon"),
            background: cfg!(target_os = "horizon"),
            ..Self::default()
        };
        for section in catalog.scenes {
            if let Some(source) = engine
                .node_by_id(&section.entry_message)
                .and_then(|n| n.source.as_ref())
            {
                archive
                    .sections
                    .entry(source.scene.clone())
                    .or_default()
                    .insert(source.line, section);
            }
        }
        Ok(archive)
    }

    fn section(&self, node: &Node) -> Option<&Section> {
        let source = node.source.as_ref()?;
        let sections = self.sections.get(&source.scene)?;
        sections
            .range(..=source.line)
            .next_back()
            .or_else(|| sections.first_key_value())
            .map(|(_, s)| s)
    }

    /// Source line ranges for the current section and its two neighboring sections.
    pub(super) fn scene_ranges(
        &self,
        node: &Node,
    ) -> Option<(std::ops::Range<u32>, std::ops::Range<u32>)> {
        let source = node.source.as_ref()?;
        let sections = self.sections.get(&source.scene)?;
        let (&start, _) = sections
            .range(..=source.line)
            .next_back()
            .or_else(|| sections.first_key_value())?;
        let previous = sections.range(..start).next_back().map(|(&line, _)| line);
        let mut following =
            sections.range((std::ops::Bound::Excluded(start), std::ops::Bound::Unbounded));
        let end = following.next().map_or(u32::MAX, |(&line, _)| line);
        let next_end = following.next().map_or(u32::MAX, |(&line, _)| line);
        Some((
            previous.map_or(0, |_| start)..end,
            previous.unwrap_or(0)..next_end,
        ))
    }

    pub(super) fn scene_title(&self, node: &Node) -> Option<&str> {
        self.section(node).map(|section| section.title.as_str())
    }

    pub(super) fn scene_entry(&self, node: &Node) -> Option<&str> {
        self.section(node)
            .map(|section| section.entry_message.as_str())
    }

    pub(super) fn cancel_double_click(&mut self) {
        self.last_click = None;
    }

    /// The zoom picture: thumbnails, the full-size copy fading in over them once decoded, and
    /// the dialogue box on top.
    fn zoom_layers(&self) -> Vec<Quad> {
        let Some(zoom) = &self.zoom else {
            return Vec::new();
        };
        let mut quads = zoom.picture.clone();
        if let Some(at) = zoom.sharp_at {
            let alpha = ((zoom.total - at) / SHARPEN_MS).clamp(0., 1.);
            for q in &zoom.sharp {
                let mut q = q.clone();
                q.tint[3] *= alpha;
                q.bottom_tint[3] *= alpha;
                quads.push(q);
            }
        }
        quads.extend_from_slice(&zoom.band);
        quads
    }

    fn visible_slots(&self) -> Range<usize> {
        let first = self.page * SLOTS_PER_PAGE + 1;
        first..first + SLOTS_PER_PAGE
    }

    fn card_rect(&self, index: usize) -> Rect {
        card_rect(self.fullscreen, index)
    }

    fn picture_rect(&self, index: usize) -> Rect {
        let [x, y, w, _] = self.card_rect(index);
        [x + 1., y + 1., w - 2., card_metrics(self.fullscreen).picture]
    }

    fn tick_zoom(&mut self, delta: u64, ready: bool) -> Option<ZoomDone> {
        let zoom = self.zoom.as_mut()?;
        zoom.elapsed += delta as f32;
        zoom.total += delta as f32;
        let (phase, elapsed, saving, slot) = (zoom.phase, zoom.elapsed, zoom.saving, zoom.slot);
        // A background load waits at full screen for what it preloads, never longer than
        // ZOOM_HOLD_MAX_MS; the other zooms finish on time.
        let waits = !saving && self.background;
        match phase {
            ZoomPhase::Out if elapsed >= zoom_out_ms() => {
                if saving {
                    zoom.phase = ZoomPhase::Back;
                    zoom.elapsed = 0.;
                    Some(ZoomDone::Save(slot))
                } else if waits && !ready {
                    zoom.phase = ZoomPhase::Hold;
                    zoom.elapsed = 0.;
                    probe(|| "放大到全屏：等待全图/音乐/存档就绪".into());
                    None
                } else {
                    self.zoom = None;
                    Some(ZoomDone::Load(slot))
                }
            }
            ZoomPhase::Hold if ready || elapsed >= ZOOM_HOLD_MAX_MS => {
                let timed_out = !ready;
                probe(|| {
                    format!(
                        "全屏停留 {elapsed:.0}ms 后读取{}",
                        if timed_out { "（等待超时）" } else { "" }
                    )
                });
                self.zoom = None;
                Some(ZoomDone::Load(slot))
            }
            ZoomPhase::Back if elapsed >= zoom_back_ms() => {
                self.zoom = None;
                None
            }
            _ => None,
        }
    }

    pub(super) fn tick_pages(&mut self, delta: u64, pointer: Option<(f32, f32)>, animated: bool) {
        self.marker.tick_duration(delta, animated, 260);
        let blend = if animated {
            1. - (-(delta as f32) / 48.).exp()
        } else {
            1.
        };
        let full = self.fullscreen;
        for (page, hover) in self.page_hover.iter_mut().enumerate() {
            let over = pointer.is_some_and(|point| contains(page_button(full, page), point));
            let target = if over { 1. } else { 0. };
            *hover += (target - *hover) * blend;
        }
    }

    fn activate_on_second_click(&mut self, slot: usize, now: Instant, pos: (f32, f32)) -> bool {
        let selected = self.selection == Some(slot);
        self.selection = Some(slot);
        if self.fullscreen {
            // Full-screen page (Switch): the hint is "选中后再按一次读取". A later tap on
            // the slot that is already selected loads it. The two taps need not be close
            // in time or in position. The windowed page keeps the double-click below.
            self.last_click = None;
            return selected;
        }
        if self
            .last_click
            .take()
            .is_some_and(|(previous, time, point)| {
                previous == slot
                    && now.duration_since(time) <= Duration::from_millis(500)
                    && (pos.0 - point.0).hypot(pos.1 - point.1) <= 6.
            })
        {
            true
        } else {
            self.last_click = Some((slot, now, pos));
            false
        }
    }
}

// Keep each caption on one line and avoid cutting a combining character in half.
fn caption(value: &str, width: f32, size: f32) -> String {
    let mut text = String::new();
    let mut advance = 0.;
    for cluster in value.trim().graphemes(true) {
        let step = size * if cluster.is_ascii() { 0.60 } else { 1. };
        if cluster.contains(['\n', '\r']) || advance + step > width - size {
            text.push('…');
            return text;
        }
        text.push_str(cluster);
        advance += step;
    }
    text
}

fn card_rect(full: bool, index: usize) -> Rect {
    let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
    if full {
        [40. + column * 305., 110. + row * 284., 285., 264.]
    } else {
        [100. + column * 274., 162. + row * 224., 258., 209.]
    }
}

// Crop all stage layers through the same camera so portraits stay in their original positions.
pub(super) fn thumbnail_quad(mut q: Quad, [x, y, w, h]: Rect, focus: f32) -> Option<Quad> {
    q.standard_art = true;
    let scale = (w / 1280.).max(h / 720.);
    let top = (720. - h / scale) * 0.25;
    let left = (1280. - w / scale) * focus;
    let [qx, qy, qw, qh] = q.rect;
    let x0 = qx.max(left);
    let y0 = qy.max(top);
    let x1 = (qx + qw).min(left + w / scale);
    let y1 = (qy + qh).min(top + h / scale);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let [u, v, uw, vh] = q.uv;
    q.uv = [
        u + uw * (x0 - qx) / qw,
        v + vh * (y0 - qy) / qh,
        uw * (x1 - x0) / qw,
        vh * (y1 - y0) / qh,
    ];
    q.rect = [
        x + (x0 - left) * scale,
        y + (y0 - top) * scale,
        (x1 - x0) * scale,
        (y1 - y0) * scale,
    ];
    Some(q)
}

pub(super) fn scene_picture(
    node: &Node,
    state: &clannad_remake::direction::State,
    now_ms: u64,
    rect: Rect,
    focus: f32,
) -> Vec<Quad> {
    let transition = state
        .transition
        .as_ref()
        .filter(|t| t.progress(now_ms) < 0.5);
    let mut frame = Frame::default();
    let (resource, portraits) = if let Some(t) = transition {
        (t.from.as_str(), t.from_portraits.as_slice())
    } else if state.resource != "CURRENT" {
        (state.resource.as_str(), state.portraits.as_slice())
    } else {
        (node.background.as_str(), node.portraits.as_slice())
    };
    if resource.is_empty() || resource == "CURRENT" {
        draw_scene(&mut frame, node.scene, 1.);
    } else {
        draw_stage(&mut frame, resource, portraits, 1.);
    }
    let calendar = transition.map_or_else(|| state.calendar.as_ref(), |t| t.from_calendar.as_ref());
    if let Some(art) = calendar.and_then(|c| clannad_remake::assets::art(&c.illustration)) {
        frame.rect([0., 0., 1280., 720.], [1.; 4]);
        frame.image(
            [25., 20., 682. * art.size[0] / art.size[1], 682.],
            art.texture,
            1.,
        );
    }
    frame
        .quads
        .into_iter()
        .filter_map(|q| thumbnail_quad(q, rect, focus))
        .collect()
}

impl Ui {
    fn archive_card(
        &self,
        snapshot: Snapshot,
        slot: usize,
        modified: Option<std::time::SystemTime>,
        with_full: bool,
    ) -> Option<Card> {
        // Copy the recorded clock before `snapshot.direction` is moved below.
        let saved_at = snapshot.saved_at;
        let node = self.engine.node_by_id(&snapshot.node_id)?;
        if snapshot.version != 1 || snapshot.story_id != self.engine.story.id {
            return None;
        }
        let primary = self.settings.text_mode.primary();
        let section = self.archive.section(node);
        let direction = match snapshot.direction {
            Some(saved) => {
                let saved = self.director.upgrade_snapshot(saved).ok()?;
                self.director.validate_snapshot(&saved, &node.id).ok()?;
                saved
            }
            None => {
                // Node-only saves are restored by seeking. Use the same state for their cards.
                let mut replay = self.director.clone();
                replay.seek(&node.id).ok()?;
                replay.snapshot()
            }
        };
        let state = &direction.state;
        let index = (slot - 1) % SLOTS_PER_PAGE;
        let [_, _, w, _] = self.archive.card_rect(index);
        let mut picture = scene_picture(
            node,
            state,
            direction.now_ms,
            self.archive.picture_rect(index),
            0.5,
        );
        mark_thumbnails(&mut picture);
        let mut full = if with_full && self.archive.fullscreen {
            scene_picture(node, state, direction.now_ms, SCREEN, 0.5)
        } else {
            Vec::new()
        };
        if with_full {
            mark_thumbnails(&mut full);
        }
        let metrics = card_metrics(self.archive.fullscreen);
        let line = text::source_text(node, primary);
        let line = text::resolve_names(line, primary == FontTarget::Japanese, &state.flags);
        let date = if section.is_some_and(|s| s.date == "prologue") {
            "序章"
        } else if state.date.starts_with("After Story") {
            &state.date
        } else {
            state.date.split('·').next().unwrap_or("").trim()
        };
        Some(Card {
            picture,
            full,
            date: date.to_owned(),
            title: section.map_or_else(
                || format!("存档 {slot:02}"),
                |s| caption(&s.title, w - 26., metrics.title_size),
            ),
            line: caption(&line, w - 26., metrics.body_size),
            saved_at: saved_at
                .map(|secs| std::time::UNIX_EPOCH + Duration::from_secs(secs))
                .or(modified)
                .map(|time| {
                    DateTime::<Local>::from(time)
                        .format("保存于  %Y.%m.%d   %H:%M")
                        .to_string()
                })
                .unwrap_or_default(),
        })
    }

    /// One directory listing instead of a stat for every empty slot number.
    fn present_save_slots(&self) -> std::collections::HashSet<usize> {
        let mut found = std::collections::HashSet::new();
        let path = self.slot(0);
        let Some(dir) = path.parent() else {
            return found;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return found;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if let Some(slot) = name
                .strip_prefix("slot-")
                .and_then(|rest| rest.strip_suffix(".json"))
                .and_then(|rest| rest.parse().ok())
            {
                found.insert(slot);
            }
        }
        found
    }

    fn read_archive_slot(&mut self, slot: usize) -> Slot {
        let path = self.slot(slot);
        // The ranking clock lives in the file. Copying the previous stamp's clock
        // left a freshly overwritten slot looking older than it is.
        let recorded = std::fs::read(&path).ok().and_then(|raw| {
            #[derive(Deserialize)]
            struct Clock {
                #[serde(default)]
                saved_at: Option<u64>,
            }
            serde_json::from_slice::<Clock>(&raw)
                .ok()
                .and_then(|clock| clock.saved_at)
        });
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => {
                self.archive
                    .stamps
                    .insert(slot, (meta.len(), meta.modified().ok(), recorded));
            }
            _ => {
                self.archive.stamps.remove(&slot);
            }
        }
        self.read_archive_slot_inner(slot)
    }

    fn read_archive_slot_inner(&self, slot: usize) -> Slot {
        let path = self.slot(slot);
        let meta = match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Slot::Unavailable,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Slot::Empty,
            Err(_) => return Slot::Unavailable,
        };
        persistence::read_snapshot(&path)
            .ok()
            .and_then(|snap| self.archive_card(snap, slot, meta.modified().ok(), false))
            .map_or(Slot::Unavailable, Slot::Saved)
    }

    fn newest_archive_slot(&mut self) -> Option<(usize, Slot)> {
        // Rank by the clock recorded inside the save, falling back to the file timestamp
        // for saves written before it existed. Account saves report no timestamps, so
        // ranking on mtime alone leaves every slot tied at 1970. Decode newest first so a
        // damaged or incompatible slot cannot hide an older readable save.
        #[derive(Deserialize)]
        struct Stamp {
            #[serde(default)]
            saved_at: Option<u64>,
        }
        let present = self.present_save_slots();
        let mut candidates = Vec::new();
        for slot in MANUAL_SLOTS {
            if !present.contains(&slot) {
                self.archive.stamps.remove(&slot);
                continue;
            }
            let path = self.slot(slot);
            let Ok(meta) = std::fs::metadata(&path) else {
                self.archive.stamps.remove(&slot);
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let (len, modified) = (meta.len(), meta.modified().ok());
            // Reading and parsing every save (each carries its whole history) on each
            // visit stalled the Switch for seconds; only changed files are read again.
            let recorded = match self.archive.stamps.get(&slot) {
                Some(&(l, m, recorded)) if l == len && m == modified => recorded,
                _ => {
                    let recorded = std::fs::read(&path)
                        .ok()
                        .and_then(|raw| serde_json::from_slice::<Stamp>(&raw).ok())
                        .and_then(|stamp| stamp.saved_at);
                    self.archive.stamps.insert(slot, (len, modified, recorded));
                    recorded
                }
            };
            candidates.push((std::cmp::Reverse((recorded, modified)), slot));
        }
        candidates.sort_unstable();
        candidates.into_iter().find_map(|(_, slot)| {
            let entry = self.read_archive_slot(slot);
            matches!(entry, Slot::Saved(_)).then_some((slot, entry))
        })
    }

    pub(super) fn open_archive(&mut self) {
        if self.archive.background {
            self.open_archive_background();
            return;
        }
        self.clear_archive_confirm();
        self.archive.zoom = None;
        self.remember_visible_cards();
        let latest = if self.view == View::Load {
            self.newest_archive_slot()
        } else {
            None
        };
        let present = self.present_save_slots();
        let target = if self.view == View::Save {
            MANUAL_SLOTS.into_iter().find(|slot| !present.contains(slot))
        } else {
            latest.as_ref().map(|(slot, _)| *slot)
        };
        self.archive.page = (target.unwrap_or(1) - 1) / SLOTS_PER_PAGE;
        self.archive.marker.snap(self.archive.page as f32);
        self.archive.page_hover.fill(0.);
        self.refresh_archive(latest);
    }

    fn remember_visible_cards(&mut self) {
        let first = self.archive.visible_slots().start;
        for (i, entry) in std::mem::take(&mut self.archive.slots).into_iter().enumerate() {
            if !matches!(entry, Slot::Pending) {
                self.archive.cards.insert(first + i, entry);
            }
        }
    }

    /// A cached card is reusable when the file's length and mtime still match the
    /// stamp recorded at the last read. Missing files stay Empty without a stat storm.
    fn cached_slot(&mut self, slot: usize) -> Option<Slot> {
        let cached = self.archive.cards.get(&slot)?;
        let stamp = self.archive.stamps.get(&slot).copied();
        let meta = std::fs::metadata(self.slot(slot)).ok();
        let fresh = match (cached, meta, stamp) {
            (Slot::Empty, None, None) => true,
            (Slot::Saved(_) | Slot::Unavailable, Some(meta), Some((len, modified, _))) => {
                meta.is_file() && meta.len() == len && meta.modified().ok() == modified
            }
            _ => false,
        };
        fresh.then(|| self.archive.cards.remove(&slot).unwrap_or_default())
    }

    fn refresh_archive(&mut self, mut cached: Option<(usize, Slot)>) {
        if self.archive.background {
            // A page the player turned to: do not jump to the newest slot afterwards.
            self.archive.follow_newest = false;
            self.refresh_archive_background();
            return;
        }
        let first = self.archive.visible_slots().start;
        let mut slots: [Slot; SLOTS_PER_PAGE] = Default::default();
        for (i, entry) in slots.iter_mut().enumerate() {
            let slot = first + i;
            *entry = match cached.take_if(|(id, _)| *id == slot) {
                Some((_, entry)) => entry,
                None => self.cached_slot(slot).unwrap_or_else(|| self.read_archive_slot(slot)),
            };
        }
        self.archive.slots = slots;
        self.archive.quick = self.slot(0).is_file();
        self.archive.selection = None;
        self.archive.cancel_double_click();
    }

    pub(super) fn set_archive_page(&mut self, page: usize) {
        if matches!(self.view, View::Save | View::Load)
            && page < PAGES
            && page != self.archive.page
            && self.archive.zoom.is_none()
            && self.archive.confirm.is_none()
        {
            if self.settings.no_window_animation {
                self.archive.marker.snap(page as f32);
            } else {
                self.archive
                    .marker
                    .select(self.archive.page as f32, page as f32);
            }
            // Keep this page's cards for the rest of the visit.
            let first = self.archive.visible_slots().start;
            for (i, entry) in std::mem::take(&mut self.archive.slots)
                .into_iter()
                .enumerate()
            {
                if !matches!(entry, Slot::Pending) {
                    self.archive.cards.insert(first + i, entry);
                }
            }
            self.archive.page = page;
            // Discard old hit targets until the next frame builds this page's targets.
            self.buttons.clear();
            self.refresh_archive(None);
        }
    }

    pub(super) fn update_archive_slot(&mut self, slot: usize) {
        if self.archive.background {
            self.update_archive_slot_background(slot);
            return;
        }
        self.archive.stamps.remove(&slot);
        self.archive.cards.remove(&slot);
        let visible = self.archive.visible_slots();
        if visible.contains(&slot) {
            self.archive.slots[slot - visible.start] = self.read_archive_slot(slot);
            self.archive.selection = Some(slot);
        }
    }

    /// Advance the page rail and the slot zoom; run the save or load the zoom was for.
    /// Called every frame: off the page it only advances the background save scan (and the
    /// title's prefetch of the page Load opens on).
    pub(super) fn tick_archive(&mut self, delta: u64) {
        if self.archive.background {
            self.poll_archive_worker(true);
        }
        if !matches!(self.view, View::Save | View::Load) {
            self.warm_archive_on_title();
            return;
        }
        let pointer = self
            .menu
            .pointer_ready()
            .then(|| self.menu.local_point(false, self.cursor));
        self.archive
            .tick_pages(delta, pointer, !self.settings.no_window_animation);
        let ready = self.archive_load_ready();
        match self.archive.tick_zoom(delta, ready) {
            Some(ZoomDone::Save(slot)) => self.save(slot),
            Some(ZoomDone::Load(slot)) => {
                let started = Instant::now();
                let _ = self.perform(Action::Load(slot));
                let failed = matches!(self.view, View::Save | View::Load);
                probe(|| {
                    format!(
                        "读取存档 {slot:02} {}，主线程用时 {:.1}ms",
                        if failed { "失败" } else { "完成" },
                        started.elapsed().as_secs_f64() * 1000.
                    )
                });
                if self.archive.background {
                    if failed {
                        self.audio.cancel_preload();
                    }
                    self.archive.full_requested = None;
                    self.archive.full_snapshot = None;
                    crate::render::request_full_art(&[]);
                }
                clannad_remake::archive_probe::flush();
            }
            None => {}
        }
    }

    /// True while the full-screen archive hides the whole stage, so the frame can skip
    /// drawing and blurring a scene nobody sees.
    pub(super) fn archive_zooming(&self) -> bool {
        self.archive.zoom.is_some()
    }

    pub(super) fn archive_covers_screen(&self) -> bool {
        self.archive.fullscreen
            && matches!(self.view, View::Save | View::Load)
            && !self.menu.closing()
            && self.menu.amount >= 1.
            && self.menu.pointer_ready()
            && self.menu.local_rect(false, SCREEN) == SCREEN
    }

    fn zoom_allowed(&self, slot: usize) -> bool {
        self.archive.fullscreen
            && !self.settings.no_window_animation
            && self.archive.visible_slots().contains(&slot)
            && self.menu.pointer_ready()
    }

    /// Save from the archive: on the full-screen page the slot first grows to the screen.
    fn slot_occupied(&self, slot: usize) -> bool {
        let visible = self.archive.visible_slots();
        if visible.contains(&slot) {
            return !matches!(self.archive.slots[slot - visible.start], Slot::Empty);
        }
        self.slot(slot).is_file()
    }

    pub(super) fn archive_confirmation_open(&self) -> bool {
        self.archive.confirm.is_some()
    }

    pub(super) fn clear_archive_confirm(&mut self) -> bool {
        let cleared = self.archive.confirm.take().is_some();
        self.archive.confirm_accept = false;
        if cleared {
            self.buttons.clear();
        }
        cleared
    }
    pub(super) fn archive_save(&mut self, slot: usize) {
        if self.archive.zoom.is_some() || self.archive.confirm.is_some() {
            return;
        }
        if self.view == View::Save
            && slot != 0
            && self.slot_occupied(slot)
        {
            self.archive.confirm = Some(slot);
            self.archive.confirm_accept = false;
            self.archive.selection = Some(slot);
            self.buttons.clear();
            return;
        }
        self.save_archive_slot(slot);
    }

    pub(super) fn confirm_archive_save(&mut self) {
        if self.view == View::Save
            && let Some(slot) = self.archive.confirm
        {
            self.clear_archive_confirm();
            self.save_archive_slot(slot);
        }
    }

    fn save_archive_slot(&mut self, slot: usize) {
        if self.view != View::Save
            || slot == 0
            || !self.zoom_allowed(slot)
            || self.director.gate == clannad_remake::direction::Gate::Ready
        {
            self.save(slot);
            return;
        }
        let mut picture = scene_picture(
            self.engine.node(),
            &self.director.state,
            self.director.now_ms,
            SCREEN,
            0.5,
        );
        // The stage art is already resident; keep it sharp for the full-screen frame.
        for q in &mut picture {
            q.thumbnail = false;
        }
        self.archive.selection = Some(slot);
        self.archive.zoom = Some(Zoom {
            slot,
            saving: true,
            from: self.archive.picture_rect((slot - 1) % SLOTS_PER_PAGE),
            picture,
            lines: Vec::new(),
            phase: ZoomPhase::Out,
            elapsed: 0.,
            textures: Vec::new(),
            sharp: Vec::new(),
            sharp_at: None,
            total: 0.,
            band: Vec::new(),
        });
    }

    fn ensure_full_picture(&mut self, slot: usize) {
        let visible = self.archive.visible_slots();
        if !visible.contains(&slot) {
            return;
        }
        let index = slot - visible.start;
        let missing = matches!(&self.archive.slots[index], Slot::Saved(card) if card.full.is_empty());
        if !missing {
            return;
        }
        let path = self.slot(slot);
        let Ok(meta) = std::fs::metadata(&path) else {
            return;
        };
        let Ok(snap) = persistence::read_snapshot(&path) else {
            return;
        };
        let Some(card) = self.archive_card(snap, slot, meta.modified().ok(), true) else {
            return;
        };
        if let Slot::Saved(existing) = &mut self.archive.slots[index] {
            existing.full = card.full;
        }
    }

    fn archive_load(&mut self, slot: usize) {
        if self.archive.zoom.is_some() {
            return;
        }
        if self.archive.background
            && self.zoom_allowed(slot)
            && self.start_background_load_zoom(slot)
        {
            return;
        }
        let visible = self.archive.visible_slots();
        if self.zoom_allowed(slot) {
            self.ensure_full_picture(slot);
        }
        let picture = if self.zoom_allowed(slot) {
            match &self.archive.slots[slot - visible.start] {
                Slot::Saved(card) => Some(card.full.clone()),
                _ => None,
            }
        } else {
            None
        };
        let Some(mut picture) = picture else {
            self.load(slot);
            return;
        };
        let lines = self.saved_dialogue_lines(slot, &mut picture);
        self.archive.selection = Some(slot);
        self.archive.zoom = Some(Zoom {
            slot,
            saving: false,
            from: self.archive.picture_rect((slot - 1) % SLOTS_PER_PAGE),
            picture,
            lines,
            phase: ZoomPhase::Out,
            elapsed: 0.,
            textures: Vec::new(),
            sharp: Vec::new(),
            sharp_at: None,
            total: 0.,
            band: Vec::new(),
        });
    }

    /// The saved line's dialogue box, laid out on the full screen so it scales
    /// inside the growing slot. Page chrome is not part of this picture.
    fn saved_dialogue_lines(&self, slot: usize, picture: &mut Vec<Quad>) -> Vec<crate::render::Text> {
        let Ok(saved) = persistence::read_snapshot(&self.slot(slot)) else {
            return Vec::new();
        };
        self.dialogue_lines_for(&saved, picture)
    }

    fn dialogue_lines_for(&self, saved: &Snapshot, picture: &mut Vec<Quad>) -> Vec<crate::render::Text> {
        let Some(node) = self.engine.node_by_id(&saved.node_id) else {
            return Vec::new();
        };
        let empty = std::collections::HashMap::new();
        let flags = saved
            .direction
            .as_ref()
            .map(|direction| &direction.state.flags)
            .unwrap_or(&empty);
        let shown = saved
            .direction
            .as_ref()
            .map(|direction| direction.state.window.shown)
            .unwrap_or(true);
        if !shown || node.text.is_empty() {
            return Vec::new();
        }
        let zh = text::resolve_names(&node.text, false, flags);
        let ja = text::resolve_names(node.japanese(), true, flags);
        let blocks = text::story_dialogue_blocks(
            &zh,
            &ja,
            self.settings.text_mode,
            node.text_size,
            &self.font_preferences,
        );
        if blocks.is_empty() {
            return Vec::new();
        }
        let mut frame = Frame::with_fonts(self.font_preferences.clone());
        let body_top = blocks[0].rect[1];
        let band_top = body_top - 16.;
        let opacity = self.settings.window_opacity;
        frame.vertical_gradient(
            [0., band_top - 36., 1280., 36.],
            [0.025, 0.065, 0.14, 0.],
            [0.025, 0.065, 0.14, opacity],
        );
        frame.rect(
            [0., band_top, 1280., 720. - band_top],
            [0.025, 0.065, 0.14, opacity],
        );
        frame.rect([80., band_top, 1120., 1.], [0.68, 0.79, 0.96, 0.28]);
        let speaker = {
            let zh = text::resolve_names(&node.speaker, false, flags);
            let ja = text::resolve_names(node.speaker_japanese(), true, flags);
            if self.settings.text_mode.primary() == crate::fonts::FontTarget::Japanese {
                ja
            } else {
                zh
            }
        };
        if !speaker.is_empty() {
            let name_size = 25.
                * self
                    .font_preferences
                    .size_scale(self.settings.text_mode.primary());
            let name_height = (name_size * 1.5).max(38.);
            let name_top = band_top - name_height - 4.;
            let name_width = if self.settings.text_mode.bilingual() { 330. } else { 200. };
            frame.rect(
                [80., name_top, name_width, name_height],
                [0.04, 0.10, 0.21, opacity],
            );
            frame.text(
                "zoom_speaker",
                speaker,
                [92., name_top, name_width - 23., name_height],
                name_size,
                [223, 235, 255, 255],
            );
            frame.text.last_mut().unwrap().font = self.settings.text_mode.primary();
            frame.text.last_mut().unwrap().font_size_is_final = true;
        }
        text::draw_blocks(&mut frame, "zoom_line", &blocks, None, [242, 246, 254, 255]);
        picture.extend(frame.quads);
        frame.text
    }

    pub(super) fn pick_archive(&mut self, slot: usize) {
        if self.view == View::Load
            && self.archive.zoom.is_none()
            && self
                .archive
                .activate_on_second_click(slot, Instant::now(), self.cursor)
        {
            self.archive_load(slot);
        }
    }

    pub(super) fn archive_key(&mut self, key: &Key) -> Option<Signal> {
        if self.archive.confirm.is_some() {
            let action = match key {
                Key::Named(NamedKey::Escape) => Action::Back,
                Key::Named(NamedKey::Enter | NamedKey::Space) if self.menu.pointer_ready() => {
                    if self.archive.confirm_accept {
                        Action::ConfirmArchiveSave
                    } else {
                        Action::Back
                    }
                }
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => {
                    self.archive.confirm_accept = true;
                    return Some(Signal::None);
                }
                Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => {
                    self.archive.confirm_accept = false;
                    return Some(Signal::None);
                }
                Key::Named(NamedKey::Tab) => {
                    self.archive.confirm_accept = !self.archive.confirm_accept;
                    return Some(Signal::None);
                }
                _ => return Some(Signal::None),
            };
            return Some(self.perform(action));
        }
        if self.archive.zoom.is_some() {
            // The selected slot is already on its way to the screen.
            return matches!(
                key,
                Key::Named(
                    NamedKey::PageUp
                        | NamedKey::PageDown
                        | NamedKey::Enter
                        | NamedKey::Space
                        | NamedKey::ArrowRight
                        | NamedKey::ArrowLeft
                        | NamedKey::ArrowDown
                        | NamedKey::ArrowUp
                        | NamedKey::Tab
                )
            )
            .then_some(Signal::None);
        }
        match key {
            Key::Named(NamedKey::PageUp) => {
                self.set_archive_page(self.archive.page.saturating_sub(1));
            }
            Key::Named(NamedKey::PageDown) => {
                self.set_archive_page(self.archive.page + 1);
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                if let Some(slot) = self.archive.selection {
                    if self.view == View::Save {
                        self.archive_save(slot);
                    } else {
                        self.archive_load(slot);
                    }
                }
            }
            Key::Named(
                k @ (NamedKey::ArrowRight
                | NamedKey::ArrowLeft
                | NamedKey::ArrowDown
                | NamedKey::ArrowUp
                | NamedKey::Tab),
            ) => {
                let visible = self.archive.visible_slots();
                let available = |index: usize| {
                    self.view == View::Save || matches!(self.archive.slots[index], Slot::Saved(_))
                };
                let current = self.archive.selection.filter(|slot| visible.contains(slot));
                let offset: i32 = match k {
                    NamedKey::ArrowLeft => -1,
                    NamedKey::ArrowUp => -(COLUMNS as i32),
                    NamedKey::ArrowDown => COLUMNS as i32,
                    _ => 1,
                };
                let first = current.map_or(0, |slot| {
                    ((slot - visible.start) as i32 + offset).rem_euclid(SLOTS_PER_PAGE as i32)
                        as usize
                });
                let direction = if offset < 0 { SLOTS_PER_PAGE - 1 } else { 1 };
                self.archive.selection = (0..SLOTS_PER_PAGE)
                    .map(|n| (first + n * direction) % SLOTS_PER_PAGE)
                    .find(|&index| available(index))
                    .map(|index| visible.start + index);
            }
            _ => return None,
        }
        self.archive.cancel_double_click();
        Some(Signal::None)
    }

    /// The page background. Full screen it fills the canvas with the scene-tinted paper;
    /// windowed it is the shared floating menu sheet.
    fn archive_surface(&mut self, f: &mut Frame) {
        if !self.archive.fullscreen {
            self.menu_surface(f, [70., 55., 1140., 610.]);
            return;
        }
        // A scene veiled in white photographed as a blank page: the slots, the
        // plus marks and "存到这里" all sat on nearly the same colour. A solid
        // paper keeps the borders readable without a second framebuffer.
        f.rect(SCREEN, [0.86, 0.90, 0.88, 1.]);
    }

    pub(super) fn draw_archive(&mut self, f: &mut Frame) {
        if clannad_remake::archive_probe::active() {
            let count = |pending: bool| {
                self.archive
                    .slots
                    .iter()
                    .filter(|s| {
                        if pending {
                            matches!(s, Slot::Pending)
                        } else {
                            matches!(s, Slot::Saved(_))
                        }
                    })
                    .count()
            };
            let (saved, pending) = (count(false), count(true));
            clannad_remake::archive_probe::frame(&format!(
                "首帧：页面已画出（{saved} 张存档卡，{pending} 张占位）"
            ));
        }
        self.archive_surface(f);
        let full = self.archive.fullscreen;
        let saving = self.view == View::Save;
        let p = self.menu.palette;
        let accent = self.menu_accent(0.95);
        let muted = if p.dark {
            [197, 213, 225, 255]
        } else {
            [69, 89, 105, 255]
        };
        let pointer = self.menu.local_point(false, self.cursor);
        let metrics = card_metrics(full);

        let (back, divider, heading, heading_size, hint) = if full {
            (
                [28., 28., 56., 56.],
                [100., 30., 1., 52.],
                [118., 18., 400., 52.],
                32.,
                [120., 66., 420., 26.],
            )
        } else {
            (
                [92., 82., 48., 48.],
                [148., 75., 1., 61.],
                [168., 65., 340., 59.],
                35.,
                [170., 117., 340., 27.],
            )
        };
        self.button(f, "archive_back", "←", back, Action::Back, true, false);
        f.rect(divider, self.menu_accent(0.60));
        f.styled_text(
            "panel_heading",
            if saving {
                "保存故事"
            } else {
                "回到故事里"
            },
            heading,
            heading_size,
            p.ink,
            TextStyle {
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        f.text(
            "archive_hint",
            match (saving, full) {
                _ if self.archive.waiting_story => "剧本加载中，存档马上显示…",
                (true, false) => "单击槽位，保存当前画面。",
                (true, true) => "选择槽位，保存当前画面。",
                (false, false) => "单击选中，双击读取。",
                (false, true) => "选中后再按一次读取。",
            },
            hint,
            15.,
            muted,
        );
        let page_rail = rail(full);
        let baseline = page_rail[1] + page_rail[3] - 1.;
        if full {
            f.rect([40., baseline, 1200., 1.], self.menu_accent(0.6));
        } else {
            f.rect([100., baseline, 1080., 1.], self.menu_accent(0.6));
        }
        let page_ink = if p.dark {
            [179, 214, 232, 255]
        } else {
            [63, 101, 124, 255]
        };
        let (page_text_y, page_text_size) = if full { (12., 19.) } else { (6., 17.) };
        for page in 0..PAGES {
            let rect = page_button(full, page);
            let [x, y, w, _] = rect;
            let selected = page == self.archive.page;
            let hover = self.archive.page_hover[page];
            let ink = if selected { p.ink } else { muted };
            let ink = std::array::from_fn(|i| {
                (ink[i] as f32 + (page_ink[i] as f32 - ink[i] as f32) * hover).round() as u8
            });
            f.styled_text(
                format!("archive_page_{page}"),
                (page + 1).to_string(),
                [x, y + page_text_y - 2. * hover, w, 29.],
                page_text_size,
                ink,
                TextStyle {
                    centered: true,
                    weight: if selected {
                        Weight::BOLD
                    } else {
                        Weight::MEDIUM
                    },
                    ..Default::default()
                },
            );
            if !selected {
                self.buttons.push(Button {
                    rect,
                    action: Action::ArchivePage(page),
                });
            }
        }
        let width = page_rail[2] / PAGES as f32;
        let center = page_rail[0] + (self.archive.marker.value + 0.5) * width;
        let bookmark = settings_design::color([page_ink[0], page_ink[1], page_ink[2]], 1.);
        f.rect(
            [center - width * 0.37, baseline - 5., width * 0.74, 6.],
            bookmark,
        );
        f.quads.last_mut().unwrap().shape = 14.;
        let zooming = self.archive.zoom.as_ref().map(|z| z.slot);
        for (index, (slot, entry)) in self
            .archive
            .visible_slots()
            .zip(&self.archive.slots)
            .enumerate()
        {
            let rect = self.archive.card_rect(index);
            let [x, y, w, h] = rect;
            let filled = matches!(entry, Slot::Saved(_));
            let enabled = saving || filled;
            let selected = self.archive.selection == Some(slot);
            let hover = enabled && zooming.is_none() && contains(rect, pointer);
            let paper = if p.dark {
                [0.010, 0.027, 0.042, 0.96]
            } else {
                [0.966, 0.973, 0.953, 0.96]
            };
            if full && (selected || hover) {
                // Soft focus: a translucent accent glow behind the card, no hard outline.
                let glow = self.menu_accent(if selected { 0.34 } else { 0.18 });
                f.rect([x - 6., y - 6., w + 12., h + 12.], glow);
                f.quads.last_mut().unwrap().rounding = [10., 0.];
            }
            f.rect(
                rect,
                [
                    paper[0],
                    paper[1],
                    paper[2],
                    if filled {
                        0.96
                    } else if full {
                        1.
                    } else if selected || hover {
                        0.55
                    } else {
                        0.27
                    },
                ],
            );
            if let Slot::Saved(card) = entry {
                let ph = metrics.picture;
                f.quads.extend_from_slice(&card.picture);
                f.vertical_gradient(
                    [x + 1., y + ph - 62., w - 2., 63.],
                    [0., 0., 0., 0.],
                    [0.003, 0.009, 0.017, 0.70],
                );
                f.text(
                    format!("slot_{slot}_date"),
                    &card.date,
                    [x + 13., y + metrics.date, w - 22., 38.],
                    metrics.date_size,
                    [255; 4],
                );
                f.rect([x + 12., y + 1., 29., 29.], [0.84, 0.88, 0.84, 1.]);
                f.quads.last_mut().unwrap().shape = 9.;
                f.styled_text(
                    format!("slot_{slot}_name"),
                    &card.title,
                    [x + 13., y + metrics.title, w - 26., 31.],
                    metrics.title_size,
                    p.ink,
                    TextStyle {
                        weight: Weight::SEMIBOLD,
                        ..Default::default()
                    },
                );
                f.game_text(
                    format!("slot_{slot}_body"),
                    &card.line,
                    [x + 13., y + metrics.body, w - 26., 25.],
                    metrics.body_size,
                    p.ink,
                );
                f.rect(
                    [x + 13., y + metrics.rule, w - 26., 1.],
                    self.menu_accent(0.45),
                );
                f.text(
                    format!("slot_{slot}_time"),
                    &card.saved_at,
                    [x + 13., y + metrics.time, w - 26., 23.],
                    metrics.time_size,
                    muted,
                );
            } else {
                let label = match (entry, saving) {
                    (Slot::Pending, _) => "读取中…",
                    (Slot::Unavailable, _) => "存档不可用",
                    (_, true) => "存到这里",
                    _ => "空位",
                };
                let (mark_y, name_y) = if full {
                    (h * 0.5 - 48., h * 0.5)
                } else {
                    (75., 107.)
                };
                let mark_size = if full { 40. } else { 21. };
                let name_size = if full { 22. } else { 16. };
                for (key, value, dy, size) in [
                    (
                        "mark",
                        if matches!(entry, Slot::Pending) {
                            "···"
                        } else if saving {
                            "＋"
                        } else {
                            "—"
                        },
                        mark_y,
                        mark_size,
                    ),
                    ("name", label, name_y, name_size),
                ] {
                    f.styled_text(
                        format!("slot_{slot}_{key}"),
                        value,
                        [x, y + dy, w, 35.],
                        size,
                        if full { [24, 48, 40, 255] } else { muted },
                        TextStyle {
                            centered: true,
                            ..Default::default()
                        },
                    );
                }
            }
            f.text(
                format!("slot_{slot}_number"),
                format!("{slot:02}"),
                [x + 16., y + 1., 32., 27.],
                16.,
                if filled { [46, 66, 80, 255] } else { muted },
            );
            if full {
                // Four strips, so the stroke does not paint over the thumbnail.
                let ink = if selected {
                    [0.05, 0.38, 0.28, 1.]
                } else if hover {
                    [0.10, 0.32, 0.24, 1.]
                } else {
                    [0.12, 0.24, 0.20, 1.]
                };
                f.rect([x, y, w, 3.], ink);
                f.rect([x, y + h - 3., w, 3.], ink);
                f.rect([x, y, 3., h], ink);
                f.rect([x + w - 3., y, 3., h], ink);
                if selected {
                    f.rect([x + 1., y + h - 5., w - 2., 4.], accent);
                }
            } else {
                f.rect(
                    rect,
                    if hover || selected {
                        accent
                    } else {
                        self.menu_accent(0.46)
                    },
                );
                let border = f.quads.last_mut().unwrap();
                if filled || hover || selected {
                    border.rounding = [1., if hover || selected { 2.4 } else { 1. }];
                } else {
                    border.shape = 8.;
                }
                if selected {
                    f.rect([x + 1., y + 109., 3., h - 110.], accent);
                }
            }
            if enabled {
                self.buttons.push(Button {
                    rect,
                    action: if saving {
                        Action::Save(slot)
                    } else {
                        Action::PickArchive(slot)
                    },
                });
            }
        }
        let used = self
            .archive
            .slots
            .iter()
            .filter(|s| !matches!(s, Slot::Empty))
            .count();
        let (count, quick, quick_mark) = if full {
            (
                [40., 672., 260., 32.],
                [1000., 664., 240., 48.],
                [1012., 709., 180., 2.],
            )
        } else {
            (
                [100., 609., 240., 31.],
                [795., 601., 202., 41.],
                [807., 638., 156., 2.],
            )
        };
        f.text(
            "archive_count",
            format!("本页存档   {used} / {SLOTS_PER_PAGE}"),
            count,
            15.,
            muted,
        );
        if !saving && self.archive.quick {
            self.button(
                f,
                "quick_load",
                if full {
                    "读取快速存档"
                } else {
                    "双击读取快速存档"
                },
                quick,
                Action::PickArchive(0),
                true,
                false,
            );
            if self.archive.selection == Some(0) {
                f.rect(quick_mark, accent);
            }
        }
        if let Some(slot) = self.archive.confirm {
            f.begin_overlay();
            f.rect(SCREEN, [0.02, 0.05, 0.08, 0.55]);
            let panel = [390., 250., 500., 220.];
            f.rect(panel, [0.93, 0.96, 0.94, 1.]);
            f.quads.last_mut().unwrap().rounding = [16., 0.];
            f.styled_text(
                "archive_overwrite",
                format!("覆盖存档 {slot:02}？"),
                [410., 280., 460., 48.],
                28.,
                [24, 48, 40, 255],
                TextStyle {
                    centered: true,
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            f.text(
                "archive_overwrite_note",
                "这个槽里已经有故事。",
                [410., 332., 460., 32.],
                16.,
                [70, 96, 86, 255],
            );
            f.text.last_mut().unwrap().style.centered = true;
            self.buttons.clear();
            for (id, label, rect, action, selected) in [
                (
                    "archive_overwrite_yes",
                    "覆盖",
                    [430., 390., 180., 52.],
                    Action::ConfirmArchiveSave,
                    self.archive.confirm_accept,
                ),
                (
                    "archive_overwrite_no",
                    "取消",
                    [670., 390., 180., 52.],
                    Action::Back,
                    !self.archive.confirm_accept,
                ),
            ] {
                if selected {
                    f.rect(rect, [0.05, 0.35, 0.27, 1.]);
                }
                self.button(f, id, label, rect, action, true, true);
                f.text.last_mut().unwrap().color = if selected {
                    [255, 252, 240, 255]
                } else {
                    [24, 48, 40, 255]
                };
            }
        }
    }

    /// The saved scene, its line and the bottom bar, painted over the archive grid and
    /// under the growing thumbnail so the grid cannot stay beside the picture.
    pub(super) fn paint_load_destination(&mut self, f: &mut Frame) {
        let Some(zoom) = self.archive.zoom.as_ref() else {
            return;
        };
        if zoom.saving {
            return;
        }
        let lines = zoom.lines.clone();
        let picture = self.archive.zoom_layers();
        place_picture(f, &picture, SCREEN);
        for mut line in lines {
            line.id = format!("dest:{}", line.id);
            f.text.push(line);
        }
        let labels = [
            ("history", "历史", Action::Open(View::History)),
            ("timeline", "时间线", Action::Open(View::Timeline)),
            ("replay", "重听", Action::Replay),
            ("auto", "自动", Action::Auto),
            ("skip", "快进", Action::Skip),
            ("save", "存档", Action::Open(View::Save)),
            ("load", "读取", Action::Open(View::Load)),
            ("preferences", "设置", Action::Open(View::Settings)),
            ("menu", "菜单", Action::Open(View::Pause)),
        ];
        let (y, h, width, gap) = if cfg!(target_os = "horizon") {
            (664., 52., 100., 4.)
        } else {
            (689., 31., 83., 1.)
        };
        f.rect([0., y, 1280., h], [0.025, 0.065, 0.14, 0.92]);
        let step = width + gap;
        let left = 1248. - (step * labels.len() as f32 - gap);
        let kept = self.buttons.len();
        for (i, (id, label, action)) in labels.into_iter().enumerate() {
            self.reading_button(
                f,
                &format!("dest_{id}"),
                label,
                [left + i as f32 * step, y, width, h],
                action,
            );
        }
        // The zoom owns the screen until it finishes; these hits would load the slot twice.
        self.buttons.truncate(kept);
    }

    /// Slot zoom, drawn after the menu layer so the page's text cannot cover the picture.
    /// A load keeps the full-screen picture as a cover over the game, then fades it.
    pub(super) fn draw_archive_zoom(&mut self, f: &mut Frame) {
        let Some(zoom) = self.archive.zoom.as_ref() else {
            return;
        };
        let from = zoom.from;
        let elapsed = zoom.elapsed;
        let phase = zoom.phase;
        let amount = match phase {
            ZoomPhase::Out => super::motion::ease_in_out(elapsed / zoom_out_ms()),
            ZoomPhase::Hold => 1.,
            ZoomPhase::Back => 1. - super::motion::ease_in_out(elapsed / zoom_back_ms()),
        };
        let rect = lerp_rect(from, SCREEN, amount);
        // The menu layer has already been painted. A new overlay is above its text,
        // so the page chrome stays behind the growing picture. The dialogue box is
        // part of that picture and scales with it.
        self.buttons.clear();
        f.begin_overlay();
        f.rect(SCREEN, [0.0, 0.0, 0.0, 0.45 * amount]);
        let shadow = 18. * (1. - amount);
        if shadow > 0.5 {
            f.rect(
                [
                    rect[0] - shadow * 0.5,
                    rect[1] - shadow * 0.2,
                    rect[2] + shadow,
                    rect[3] + shadow,
                ],
                [0.0, 0.0, 0.0, 0.28],
            );
            f.quads.last_mut().unwrap().rounding = [shadow, 0.];
        }
        f.rect(rect, [0.0, 0.0, 0.0, 1.]);
        let picture = self.archive.zoom_layers();
        let lines = self.archive.zoom.as_ref().unwrap().lines.clone();
        place_picture(f, &picture, rect);
        let (sx, sy) = (rect[2] / 1280., rect[3] / 720.);
        let scale = sx.min(sy);
        for line in lines {
            let mut line = line;
            line.rect = [
                rect[0] + line.rect[0] * sx,
                rect[1] + line.rect[1] * sy,
                line.rect[2] * sx,
                line.rect[3] * sy,
            ];
            line.presentation_scale *= scale;
            line.id = format!("zoom:{}", line.id);
            f.text.push(line);
        }
    }
}

/// Background save reading (the Switch). See `prefetch`.
impl Ui {
    /// The story finished parsing: refill a page opened while it was loading, or start the
    /// background scan so the page is ready before it is asked for.
    pub(super) fn archive_story_ready(&mut self) {
        if !self.archive.background {
            return;
        }
        if matches!(self.view, View::Save | View::Load) {
            probe(|| "剧本就绪：读取页填入存档".into());
            self.open_archive();
        } else if self.title_intro_done() {
            self.ensure_archive_worker();
            self.start_archive_scan();
        }
    }

    fn ensure_archive_worker(&mut self) -> bool {
        if self.archive.worker.is_none() {
            self.archive.worker = prefetch::Worker::spawn();
        }
        self.archive.worker.is_some()
    }

    fn start_archive_scan(&mut self) {
        if self.archive.scanning {
            return;
        }
        let Some(worker) = &self.archive.worker else {
            return;
        };
        let known = self
            .archive
            .meta
            .iter()
            .map(|(&slot, (stamp, _))| (slot, *stamp))
            .collect();
        if worker.scan(self.save_dir.clone(), MANUAL_SLOTS, known) {
            self.archive.scanning = true;
            probe(|| "后台扫描存档开始".into());
        }
    }

    /// Apply what the worker has finished. `rebuild`: refresh the visible cards it touched.
    fn poll_archive_worker(&mut self, rebuild: bool) {
        let Some(worker) = &self.archive.worker else {
            return;
        };
        let messages: Vec<prefetch::Done> = worker.done.try_iter().collect();
        if messages.is_empty() {
            return;
        }
        let mut changed = Vec::new();
        let mut listed = false;
        let mut scanned_now = false;
        for message in messages {
            match message {
                prefetch::Done::Listed(present) => {
                    self.archive.present = Some(present);
                    listed = true;
                }
                prefetch::Done::Meta { slot, stamp, light } => {
                    self.archive.meta.insert(slot, (stamp, light));
                    self.archive.cards.remove(&slot);
                    changed.push(slot);
                }
                prefetch::Done::Unchanged(_) => {}
                prefetch::Done::Missing(slot) => {
                    self.archive.meta.remove(&slot);
                    self.archive.cards.remove(&slot);
                    if let Some(present) = &mut self.archive.present {
                        present.remove(&slot);
                    }
                    changed.push(slot);
                }
                prefetch::Done::Scanned { millis, read } => {
                    self.archive.scanning = false;
                    self.archive.scanned = true;
                    scanned_now = true;
                    let known = self.archive.meta.len();
                    probe(|| {
                        format!("后台扫描完成 {millis:.1}ms：重新读取 {read} 个，已知 {known} 个存档")
                    });
                }
                prefetch::Done::Full { slot, snapshot } => {
                    if self.archive.full_requested == Some(slot) {
                        self.archive.full_snapshot = Some((slot, snapshot));
                    }
                }
            }
        }
        if !rebuild
            || !matches!(self.view, View::Save | View::Load)
            || self.archive.waiting_story
        {
            return;
        }
        if scanned_now && self.archive.follow_newest && self.view == View::Load {
            self.archive.follow_newest = false;
            if let Some(slot) = self.newest_from_meta() {
                let page = (slot - 1) / SLOTS_PER_PAGE;
                if page != self.archive.page && self.archive.zoom.is_none() {
                    probe(|| format!("最新存档是 {slot:02}：翻到第 {} 页", page + 1));
                    self.remember_visible_cards();
                    self.archive.page = page;
                    self.archive.marker.snap(page as f32);
                    self.buttons.clear();
                    self.fill_visible_slots(true);
                    return;
                }
            }
        }
        let visible = self.archive.visible_slots();
        for (i, slot) in visible.clone().enumerate() {
            let pending = matches!(self.archive.slots[i], Slot::Pending);
            if changed.contains(&slot) || (pending && (listed || scanned_now || self.archive.meta.contains_key(&slot))) {
                self.archive.slots[i] = self.card_from_meta(slot);
            }
        }
    }

    /// A card from the worker's metadata; `Pending` while that slot is still being read.
    fn card_from_meta(&self, slot: usize) -> Slot {
        if let Some(present) = &self.archive.present
            && !present.contains(&slot)
        {
            return Slot::Empty;
        }
        match self.archive.meta.get(&slot) {
            Some((stamp, Some(light))) => {
                let started = Instant::now();
                let card = self.archive_card(light.snapshot(), slot, stamp.1, false);
                probe(|| {
                    format!(
                        "存档 {slot:02} 卡片生成 {:.1}ms{}",
                        started.elapsed().as_secs_f64() * 1000.,
                        if card.is_some() { "" } else { "（不可用）" }
                    )
                });
                card.map_or(Slot::Unavailable, Slot::Saved)
            }
            Some((_, None)) => Slot::Unavailable,
            None if self.archive.scanned && !self.archive.scanning => Slot::Empty,
            None => Slot::Pending,
        }
    }

    /// The newest readable manual save among what the worker has read.
    fn newest_from_meta(&self) -> Option<usize> {
        let mut candidates: Vec<_> = self
            .archive
            .meta
            .iter()
            .filter(|(slot, (_, light))| {
                MANUAL_SLOTS.contains(slot)
                    && light.is_some()
                    && self
                        .archive
                        .present
                        .as_ref()
                        .is_none_or(|present| present.contains(slot))
            })
            .map(|(&slot, (stamp, light))| {
                let saved_at = light.as_ref().and_then(|l| l.saved_at);
                (std::cmp::Reverse((saved_at, stamp.1)), slot)
            })
            .collect();
        candidates.sort_unstable();
        candidates.into_iter().map(|(_, slot)| slot).find(|&slot| {
            self.engine
                .node_by_id(&self.archive.meta[&slot].1.as_ref().unwrap().node_id)
                .is_some()
        })
    }

    fn fill_visible_slots(&mut self, use_cache: bool) {
        let first = self.archive.visible_slots().start;
        let mut slots: [Slot; SLOTS_PER_PAGE] = Default::default();
        for (i, entry) in slots.iter_mut().enumerate() {
            let slot = first + i;
            let cached = if use_cache {
                self.archive.cards.remove(&slot)
            } else {
                None
            };
            *entry = match cached {
                Some(card) if !matches!(card, Slot::Pending) => card,
                _ => self.card_from_meta(slot),
            };
        }
        self.archive.slots = slots;
    }

    fn refresh_archive_background(&mut self) {
        self.fill_visible_slots(true);
        self.archive.selection = None;
        self.archive.cancel_double_click();
    }

    fn open_archive_background(&mut self) {
        let started = Instant::now();
        self.clear_archive_confirm();
        self.archive.zoom = None;
        self.remember_visible_cards();
        self.archive.page_hover.fill(0.);
        self.archive.selection = None;
        self.archive.cancel_double_click();
        if self.story_loading() {
            // Show the page now; `archive_story_ready` fills it in.
            self.archive.waiting_story = true;
            self.archive.page = 0;
            self.archive.marker.snap(0.);
            self.archive.slots = std::array::from_fn(|_| Slot::Pending);
            self.archive.quick = false;
            probe(|| "页面状态已创建：剧本仍在解析，先显示占位".into());
            return;
        }
        self.archive.waiting_story = false;
        if !self.ensure_archive_worker() {
            // No thread to read on: fall back to reading here.
            self.archive.background = false;
            self.open_archive();
            return;
        }
        self.poll_archive_worker(false);
        // Re-check the files in the background; what is cached is shown meanwhile.
        self.start_archive_scan();
        let target = if self.view == View::Save {
            if self.archive.present.is_none() {
                self.archive.present = Some(self.present_save_slots());
            }
            let present = self.archive.present.as_ref().unwrap();
            self.archive.follow_newest = false;
            MANUAL_SLOTS.into_iter().find(|slot| !present.contains(slot))
        } else if self.archive.scanned {
            self.archive.follow_newest = false;
            self.newest_from_meta()
        } else {
            self.archive.follow_newest = true;
            None
        };
        self.archive.page = (target.unwrap_or(1) - 1) / SLOTS_PER_PAGE;
        self.archive.marker.snap(self.archive.page as f32);
        self.fill_visible_slots(true);
        self.archive.quick = self.slot(0).is_file();
        if clannad_remake::archive_probe::active() {
            let ready = self
                .archive
                .slots
                .iter()
                .filter(|s| !matches!(s, Slot::Pending))
                .count();
            let follow = self.archive.follow_newest;
            let page = self.archive.page + 1;
            probe(|| {
                format!(
                    "页面状态已创建 {:.1}ms：第 {page} 页，{ready} 格就绪，{} 格读取中{}",
                    started.elapsed().as_secs_f64() * 1000.,
                    SLOTS_PER_PAGE - ready,
                    if follow { "（最新存档未知，扫描完后翻过去）" } else { "" }
                )
            });
        }
    }

    fn update_archive_slot_background(&mut self, slot: usize) {
        self.archive.cards.remove(&slot);
        let path = self.slot(slot);
        match prefetch::stamp_of(&path) {
            Some(stamp) => {
                let light = prefetch::read_light(&path, slot);
                self.archive.meta.insert(slot, (stamp, light));
                if let Some(present) = &mut self.archive.present {
                    present.insert(slot);
                }
            }
            None => {
                self.archive.meta.remove(&slot);
                if let Some(present) = &mut self.archive.present {
                    present.remove(&slot);
                }
            }
        }
        let visible = self.archive.visible_slots();
        if visible.contains(&slot) {
            self.archive.slots[slot - visible.start] = self.card_from_meta(slot);
            self.archive.selection = Some(slot);
        }
    }

    /// On the title, once it is operable and the story is in: scan the saves, then build the
    /// cards of the page Load will open on (one per frame) and queue their thumbnails.
    fn warm_archive_on_title(&mut self) {
        if !self.archive.background
            || self.archive.warmed
            || self.view != View::Title
            || self.story_loading()
            || !self.title_intro_done()
        {
            return;
        }
        if !self.ensure_archive_worker() {
            self.archive.warmed = true;
            return;
        }
        if !self.archive.scanned {
            self.start_archive_scan();
            return;
        }
        let Some(newest) = self.newest_from_meta() else {
            self.archive.warmed = true;
            return;
        };
        let first = (newest - 1) / SLOTS_PER_PAGE * SLOTS_PER_PAGE + 1;
        for slot in first..first + SLOTS_PER_PAGE {
            if !self.archive.cards.contains_key(&slot) {
                let card = self.card_from_meta(slot);
                if !matches!(card, Slot::Pending) {
                    self.archive.cards.insert(slot, card);
                }
                return;
            }
        }
        let textures: Vec<usize> = (first..first + SLOTS_PER_PAGE)
            .filter_map(|slot| match self.archive.cards.get(&slot) {
                Some(Slot::Saved(card)) => Some(picture_textures(&card.picture)),
                _ => None,
            })
            .flatten()
            .collect();
        crate::render::request_thumbnails(&textures);
        self.archive.warmed = true;
        clannad_remake::startup_mark(&format!(
            "  存档页预取：第 {} 页卡片已生成，{} 张缩略图排队",
            (newest - 1) / SLOTS_PER_PAGE + 1,
            textures.len()
        ));
        clannad_remake::startup_flush();
    }

    /// The parsed save for `load`, when the zoom fetched it in the background.
    pub(super) fn take_prefetched_save(&mut self, slot: usize) -> Option<Snapshot> {
        let (fetched, result) = self.archive.full_snapshot.take()?;
        self.archive.full_requested = None;
        if fetched != slot {
            return None;
        }
        result.ok()
    }

    /// Everything a background load preloads is in: full-size art, music, parsed save.
    fn archive_load_ready(&mut self) -> bool {
        let Some(zoom) = self.archive.zoom.as_ref() else {
            return false;
        };
        if zoom.saving {
            return true;
        }
        let art = crate::render::full_art_ready(&zoom.textures);
        if art && zoom.sharp_at.is_none() && !zoom.sharp.is_empty() {
            let total = zoom.total;
            probe(|| format!("全图就绪（放大开始后 {total:.0}ms），淡入清晰画面"));
            self.archive.zoom.as_mut().unwrap().sharp_at = Some(total);
        }
        let snapshot =
            self.archive.full_requested.is_none() || self.archive.full_snapshot.is_some();
        art && snapshot && self.audio.preload_ready()
    }

    /// Load zoom, Switch: start from the cached card data (no file read on the tap), decode the
    /// picture's full-size art, the music and the voice line, and parse the save, all while
    /// the slot grows to the screen.
    fn start_background_load_zoom(&mut self, slot: usize) -> bool {
        let started = Instant::now();
        let Some((_, Some(light))) = self.archive.meta.get(&slot) else {
            return false;
        };
        let snapshot = light.snapshot();
        let Some(node) = self.engine.node_by_id(&snapshot.node_id) else {
            return false;
        };
        // Node-only (old) saves need a replay to know their stage; the old path handles them.
        let Some(saved) = snapshot.direction.clone() else {
            return false;
        };
        let Ok(direction) = self.director.upgrade_snapshot(saved) else {
            return false;
        };
        let state = &direction.state;
        let mut picture = scene_picture(node, state, direction.now_ms, SCREEN, 0.5);
        mark_thumbnails(&mut picture);
        let mut sharp = picture.clone();
        for q in &mut sharp {
            q.thumbnail = false;
        }
        let textures = if picture.iter().any(|q| q.thumbnail) {
            picture_textures(&picture)
        } else {
            // Already full size (desktop): nothing to sharpen.
            sharp.clear();
            Vec::new()
        };
        let music = state.music.resource.as_deref().map(music_theme);
        let voice = if state.effects.message_voice_bound {
            state.effects.message_voice.clone()
        } else {
            node.voice.clone()
        };
        let mut band = Vec::new();
        let lines = self.dialogue_lines_for(&snapshot, &mut band);
        crate::render::request_full_art(&textures);
        self.audio.preload_scene(music, voice.as_deref());
        let path = self.slot(slot);
        self.archive.full_snapshot = None;
        self.archive.full_requested = self
            .archive
            .worker
            .as_ref()
            .is_some_and(|worker| worker.full(slot, path))
            .then_some(slot);
        self.archive.selection = Some(slot);
        self.archive.zoom = Some(Zoom {
            slot,
            saving: false,
            from: self.archive.picture_rect((slot - 1) % SLOTS_PER_PAGE),
            picture,
            lines,
            phase: ZoomPhase::Out,
            elapsed: 0.,
            textures: textures.clone(),
            sharp,
            sharp_at: None,
            total: 0.,
            band,
        });
        clannad_remake::archive_probe::begin("读取存档（放大过渡）");
        let count = textures.len();
        probe(|| {
            format!(
                "存档 {slot:02} 开始放大：准备用时 {:.1}ms，{count} 张全图排队，BGM {}，语音 {}",
                started.elapsed().as_secs_f64() * 1000.,
                music.unwrap_or("无"),
                voice.as_deref().unwrap_or("无")
            )
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_two_nearby_clicks_on_the_same_slot_activate_it() {
        let mut album = Archive::default();
        let start = Instant::now();
        let mut click = |slot, ms, x| {
            album.activate_on_second_click(slot, start + Duration::from_millis(ms), (x, 100.))
        };
        assert!(!click(1, 0, 10.));
        assert!(!click(8, 40, 10.));
        assert!(!click(8, 700, 10.));
        assert!(!click(8, 730, 80.));
        assert!(click(8, 770, 83.));
        assert!(!click(8, 800, 83.));
    }

    #[test]
    fn switch_load_is_a_second_tap_on_the_selected_slot() {
        let mut album = Archive::default();
        album.fullscreen = true;
        let start = Instant::now();
        assert!(!album.activate_on_second_click(4, start, (10., 100.)));
        assert_eq!(album.selection, Some(4));
        // Another slot only becomes the selection, however far or late the tap is.
        assert!(!album.activate_on_second_click(
            5,
            start + Duration::from_millis(50),
            (400., 400.)
        ));
        assert_eq!(album.selection, Some(5));
        // Same slot again: past 6 px and past 500 ms, and it still loads.
        assert!(album.activate_on_second_click(5, start + Duration::from_millis(800), (12., 100.)));
        assert_eq!(album.selection, Some(5));
    }

    fn label(frame: &Frame, id: &str) -> String {
        frame
            .text
            .iter()
            .find(|text| text.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .value
            .clone()
    }

    #[test]
    fn quick_load_label_matches_a_second_tap_on_switch_and_a_double_click_on_desktop() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-quick-tap");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        let snap = ui.engine.snapshot();
        persistence::write_snapshot(&ui.slot(0), &snap).unwrap();
        persistence::write_snapshot(&ui.slot(6), &snap).unwrap();
        ui.perform(Action::Jump("chapter1.01100".into()));

        ui.archive.fullscreen = true;
        ui.perform(Action::Open(View::Load));
        let frame = ui.frame();
        assert_eq!(label(&frame, "quick_load"), "读取快速存档");
        assert_eq!(label(&frame, "archive_hint"), "选中后再按一次读取。");
        ui.pointer_moved((30., 40.));
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Load);
        assert_eq!(ui.archive.selection, Some(6));
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        ui.pointer_moved((240., 180.));
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");

        ui.pointer_moved((30., 40.));
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::PickArchive(0));
        assert_eq!(ui.view, View::Load);
        ui.pointer_moved((240., 180.));
        ui.perform(Action::PickArchive(0));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");

        // Windowed page: a second click farther than 6 px only reselects.
        ui.archive.fullscreen = false;
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Load));
        let frame = ui.frame();
        assert_eq!(label(&frame, "quick_load"), "双击读取快速存档");
        assert_eq!(label(&frame, "archive_hint"), "单击选中，双击读取。");
        ui.pointer_moved((30., 40.));
        ui.perform(Action::PickArchive(6));
        ui.pointer_moved((240., 180.));
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Load);
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");

        ui.pointer_moved((30., 40.));
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::PickArchive(0));
        ui.pointer_moved((240., 180.));
        ui.perform(Action::PickArchive(0));
        assert_eq!(ui.view, View::Load);
        ui.pointer_moved((240., 180.));
        ui.perform(Action::PickArchive(0));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn reopening_archive_locates_the_latest_manual_save_or_first_free_slot() {
        use std::fs;
        let (mut ui, path) = super::super::tests::temporary_ui("archive-entry-pages");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Load));
        assert_eq!(ui.archive.page, 0);

        let snapshot = ui.engine.snapshot();
        for (slot, seconds) in [(0, 500), (9, 100), (74, 200)] {
            // Stamp the save's own clock. Account saves report no file timestamps, so
            // the ordering must not rely on set_modified(), which that filesystem
            // does not implement.
            let mut stamped = snapshot.clone();
            stamped.saved_at = Some(seconds);
            persistence::write_snapshot(&ui.slot(slot), &stamped).unwrap();
        }
        for slot in 1..=8 {
            fs::write(ui.slot(slot), "invalid").unwrap();
        }
        ui.perform(Action::Open(View::Save));
        assert_eq!(ui.archive.page, 1); // Slot 10 is the first free position.
        ui.set_archive_page(7);
        assert_eq!(ui.archive.page, 7);
        ui.perform(Action::Open(View::Load));
        assert_eq!(ui.archive.page, 9);
        assert_eq!(ui.archive.marker.value, 9.);
        assert!(matches!(ui.archive.slots[1], Slot::Saved(_)));
        // Overwriting an earlier slot should move the next entry back to its page.
        ui.perform(Action::Open(View::Save));
        ui.perform(Action::Save(9));
        assert_eq!(ui.archive.confirm, Some(9));
        assert_eq!(ui.view, View::Save);
        ui.perform(Action::ConfirmArchiveSave);
        assert_eq!(ui.archive.confirm, None);
        assert_eq!(ui.archive.page, 1);
        ui.perform(Action::Open(View::Load));
        assert_eq!(ui.archive.page, 1);
        fs::remove_file(ui.slot(3)).unwrap();
        ui.perform(Action::Open(View::Save));
        assert_eq!(ui.archive.page, 0);
        for slot in MANUAL_SLOTS {
            if !ui.slot(slot).exists() {
                fs::write(ui.slot(slot), "occupied").unwrap();
            }
        }
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::Open(View::Save));
        assert_eq!(ui.archive.page, 0);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn overwrite_confirmation_owns_keyboard_and_cancels_without_writing() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-confirm-cancel");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        persistence::write_snapshot(&ui.slot(3), &ui.engine.snapshot()).unwrap();
        let original = std::fs::read(ui.slot(3)).unwrap();
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Save));
        ui.perform(Action::Save(3));
        assert_eq!(ui.archive.confirm, Some(3));
        assert!(!ui.archive.confirm_accept);
        let page = ui.archive.page;
        ui.key_pressed(&Key::Named(NamedKey::PageDown));
        ui.set_archive_page(page + 1);
        assert_eq!(ui.archive.page, page);
        ui.key_pressed(&Key::Named(NamedKey::ArrowLeft));
        assert!(ui.archive.confirm_accept);
        assert_eq!(ui.archive.selection, Some(3));
        ui.key_pressed(&Key::Named(NamedKey::ArrowRight));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.archive.confirm, None);
        assert_eq!(ui.view, View::Save);
        assert_eq!(std::fs::read(ui.slot(3)).unwrap(), original);

        ui.perform(Action::Save(3));
        ui.key_pressed(&Key::Named(NamedKey::Escape));
        assert_eq!(ui.archive.confirm, None);
        assert_eq!(ui.view, View::Save);
        assert_eq!(std::fs::read(ui.slot(3)).unwrap(), original);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn overwrite_confirmation_saves_the_prompted_slot_from_keyboard_or_touch() {
        use winit::event::MouseButton;
        let (mut ui, path) = super::super::tests::temporary_ui("archive-confirm-accept");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        let old = ui.engine.snapshot();
        for slot in [3, 4] {
            persistence::write_snapshot(&ui.slot(slot), &old).unwrap();
        }
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Save));
        ui.archive.selection = Some(4);
        ui.perform(Action::Save(3));
        ui.perform(Action::Save(4));
        assert_eq!(ui.archive.confirm, Some(3));
        ui.key_pressed(&Key::Named(NamedKey::Tab));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert_eq!(
            persistence::read_snapshot(&ui.slot(3)).unwrap().node_id,
            "chapter1.01100"
        );
        assert_eq!(
            persistence::read_snapshot(&ui.slot(4)).unwrap().node_id,
            old.node_id
        );
        assert_eq!(ui.archive.confirm, None);

        ui.perform(Action::Save(4));
        let frame = ui.frame();
        assert_eq!(ui.buttons.len(), 2);
        assert!(frame.text.iter().any(|t| t.id == "archive_overwrite_yes"));
        ui.pointer_moved((520., 416.));
        ui.mouse_pressed(MouseButton::Left);
        ui.mouse_released(MouseButton::Left, &[]);
        assert_eq!(
            persistence::read_snapshot(&ui.slot(4)).unwrap().node_id,
            "chapter1.01100"
        );
        assert_eq!(ui.archive.confirm, None);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn old_and_new_slots_share_the_album_and_keep_their_story_positions() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-eight");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        persistence::write_snapshot(&ui.slot(6), &ui.engine.snapshot()).unwrap();
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Save));
        ui.frame();
        assert_eq!(
            ui.buttons
                .iter()
                .filter(|b| matches!(b.action, Action::Save(_)))
                .count(),
            SLOTS_PER_PAGE
        );
        ui.perform(Action::Save(8));
        ui.perform(Action::Open(View::Load));
        let f = ui.frame();
        assert_eq!(
            f.text
                .iter()
                .find(|t| t.id == "archive_count")
                .unwrap()
                .value,
            "本页存档   2 / 8"
        );
        assert_eq!(
            f.text.iter().find(|t| t.id == "slot_8_name").unwrap().value,
            "夜晚的小镇"
        );
        assert!(
            !ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::PickArchive(7)))
        );
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Load);
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::PickArchive(8));
        ui.perform(Action::PickArchive(8));
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn full_screen_slots_zoom_to_the_screen_before_saving_and_loading() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-zoom");
        ui.archive.fullscreen = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Save));
        ui.menu.tick(1000, true);
        // The settled page covers the canvas, so the stage is neither drawn nor frosted.
        assert!(ui.archive_covers_screen());
        assert!(ui.frame().frost.is_none());
        ui.perform(Action::Save(3));
        assert!(ui.archive.zoom.is_some());
        assert!(!ui.slot(3).exists());
        ui.frame();
        assert!(ui.buttons.is_empty());
        ui.tick_archive(ZOOM_OUT_MS as u64 + 1);
        assert!(ui.slot(3).exists());
        assert!(matches!(ui.archive.slots[2], Slot::Saved(_)));
        ui.tick_archive(ZOOM_BACK_MS as u64 + 1);
        assert!(ui.archive.zoom.is_none());

        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Load));
        ui.menu.tick(1000, true);
        ui.frame();
        ui.perform(Action::PickArchive(3));
        ui.perform(Action::PickArchive(3));
        assert_eq!(ui.view, View::Load);
        assert!(ui.archive.zoom.is_some());
        ui.tick_archive(ZOOM_OUT_MS as u64 + 1);
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn load_zoom_keeps_page_text_under_the_picture_and_the_dialogue_ready() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-zoom-cover");
        ui.archive.fullscreen = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Save));
        ui.menu.tick(1000, true);
        ui.frame();
        ui.perform(Action::Save(3));
        ui.tick_archive(zoom_out_ms() as u64 + 1);
        ui.tick_archive(zoom_back_ms() as u64 + 1);
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Load));
        ui.menu.tick(1000, true);
        ui.frame();
        ui.perform(Action::PickArchive(3));
        ui.perform(Action::PickArchive(3));
        assert!(ui.archive.zoom.is_some());
        ui.tick_archive(80);
        let growing = ui.frame();
        let (quads, text) = growing.overlay_start.expect("zoom picture is its own overlay");
        let heading = growing
            .text
            .iter()
            .position(|item| item.id == "panel_heading")
            .expect("save page title");
        assert!(heading < text, "page text is under the growing picture");
        assert!(
            growing.text[text..]
                .iter()
                .any(|item| item.id.contains("zoom_line")),
            "the dialogue box scales inside the picture"
        );
        assert!(quads < growing.quads.len());
        ui.tick_archive(zoom_out_ms() as u64);
        assert_eq!(ui.view, View::Play);
        assert!(!ui.archive_zooming());
        assert_eq!(ui.director.state.window.opacity(ui.director.now_ms), 1.);
        assert!(
            ui.frame()
                .text
                .iter()
                .any(|item| item.id == "dialogue" && item.color[3] == 255),
            "the game dialogue is already up when the zoom finishes"
        );
        std::fs::remove_dir_all(path).unwrap();
    }
}
