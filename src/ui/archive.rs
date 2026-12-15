//! Save / load page: "winter letter" paper, two columns of wide slot cards.
//!
//! One layout for desktop and Switch, drawn to the Switch budget: flat paper,
//! hairlines, one accent wash for focus, and motion that is only translation
//! and opacity (`motion::stagger` on entry, `motion::focus_blend` for focus).
//! The visible page is read on entry or on page turn, then cached cards draw.
//! The first nine tabs are fixed grids; the tenth keeps the same cards but
//! scrolls a sparse list past slot 80, sharing the eight cached previews.
//! Upstream's branch history, resume/quick entries and load confirmation live
//! on the same paper (`controls`); only their prompt overlay is drawn there.
// `controls::archive_heading`/`archive_footer` are superseded by the winter
// entries drawn in `draw_archive`; its prompt overlay is still used.
#[allow(dead_code)]
mod controls;
use super::design;
use super::motion;
use super::*;
use crate::render::{Quad, TextStyle};
use chrono::{DateTime, Local};
use clannad_remake::story::{Node, Snapshot};
use controls::{BranchPage, Prompt};
use glyphon::Weight;
use serde::Deserialize;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use winit::keyboard::{Key, NamedKey};

const PAGES: usize = 10;
const SLOTS_PER_PAGE: usize = 8;
/// Two columns of wide cards (was a 4x2 grid of tall cards).
const COLUMNS: usize = 2;
/// The tenth tab scrolls past slot 80: imported saves beyond the grid live in
/// a sparse list behind it (see `Archive::index_list`).
const LIST_PAGE: usize = PAGES - 1;
const LIST_FIRST: usize = LIST_PAGE * SLOTS_PER_PAGE + 1;
const SCREEN: Rect = [0., 0., 1280., 720.];
/// Card geometry: 2 columns x 4 rows inside the shared page margin.
/// 64 + 564 + 24 + 564 = 1216, and 140 + 4*112 + 3*12 = 624, leaving the
/// bottom strip (636..688) for the page navigation and the quick control.
const CARD_W: f32 = 564.;
const CARD_H: f32 = 112.;
const CARD_GAP_X: f32 = 24.;
const CARD_GAP_Y: f32 = 12.;
const CARDS_Y: f32 = 140.;
/// Scrollbar track for the final tab, in the right paper margin level with the
/// cards: they end at x=1216 and span y=140..624 (4 rows of 112 plus gaps).
const LIST_TRACK: Rect = [1228., CARDS_Y, 20., 484.];
/// 160x90 is exactly 16:9, so a card picture maps linearly onto the screen
/// for the slot zoom, with no squash at any point of the grow.
const PICTURE_W: f32 = 160.;
const PICTURE_H: f32 = 90.;
/// Text column inside a card, right of the thumbnail.
const TEXT_DX: f32 = 188.;
const TEXT_W: f32 = CARD_W - TEXT_DX - 16.;
/// Bottom page navigation: prev arrow, ten page numbers, next arrow.
const NAV_Y: f32 = 636.;
const NAV_H: f32 = 52.;
const PAGE_W: f32 = 40.;
const ARROW_W: f32 = 48.;
/// A selected slot grows from its picture to the whole screen before it is saved or loaded.
/// The official quick-load grows across about 300 ms and is already the game when it fills.
const ZOOM_OUT_MS: f32 = 300.;
/// After saving, the picture settles back into its (now updated) slot.
const ZOOM_BACK_MS: f32 = 260.;

/// Where a card's picture sits inside the card, for the prompt preview in
/// `controls`: pictures are stored relative to this rect.
fn preview_rect(_slot: usize, _branch: bool) -> Rect {
    [0., 0., PICTURE_W, PICTURE_H]
}

fn zoom_out_ms() -> f32 {
    ZOOM_OUT_MS
}
fn zoom_back_ms() -> f32 {
    super::motion::paced(ZOOM_BACK_MS, 280.)
}
/// The quick control in the bottom-right corner: quick load on the load page,
/// quick save (slot 0, written in place, no zoom) on the save page.
fn quick_load_control() -> Rect {
    [976., 640., 240., 48.]
}

/// 16:9 picture sitting on the quick-load control. The control is shorter than
/// 16:9, so the picture takes the control's width, is centered on it, and is
/// shifted only if it would leave the 1280×720 canvas. Lerping this rect to the
/// screen keeps width/height at 16:9 for every frame, so the scene is not squashed.
fn quick_zoom_origin() -> Rect {
    let button = quick_load_control();
    let width = button[2];
    let height = width * 720. / 1280.;
    let x = button[0] + (button[2] - width) * 0.5;
    let y = (button[1] + (button[3] - height) * 0.5).clamp(0., 720. - height);
    [x.clamp(0., 1280. - width), y, width, height]
}

fn ms_since(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

/// Where opening the save page records its stages. On the console this is the SD card
/// folder next to the other logs (`startup-times.txt`). Account saves themselves are not
/// a file the player can open, so the log does not live in the save filesystem.
pub(super) fn save_open_log_path(save_dir: &std::path::Path) -> std::path::PathBuf {
    if cfg!(target_os = "horizon") {
        std::path::PathBuf::from("sdmc:/switch/clannad-remake/save-open.txt")
    } else {
        save_dir.join("save-open.txt")
    }
}

/// `saved_at` sits at the end of the pretty-printed snapshot. Reading that tail avoids
/// deserialising every save's full history just to decide which page to show.
fn saved_at_in(buf: &[u8]) -> Option<u64> {
    let key = b"\"saved_at\"";
    let pos = buf.windows(key.len()).rposition(|window| window == key)?;
    let mut rest = &buf[pos + key.len()..];
    while rest
        .first()
        .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b':')
    {
        rest = &rest[1..];
    }
    if rest.starts_with(b"null") {
        return None;
    }
    let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()
}

fn read_saved_at(path: &std::path::Path) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len == 0 || len > persistence::MAX_SAVE_BYTES {
        return None;
    }
    let window = 64 * 1024;
    let start = len.saturating_sub(window);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    if let Some(stamp) = saved_at_in(&buf) {
        return Some(stamp);
    }
    if start == 0 {
        return None;
    }
    saved_at_in(&std::fs::read(path).ok()?)
}

fn page_nav_x() -> f32 {
    (1280. - (ARROW_W * 2. + PAGE_W * PAGES as f32)) * 0.5
}

/// Hit rect of one page number in the bottom navigation.
fn page_button(page: usize) -> Rect {
    [
        page_nav_x() + ARROW_W + page as f32 * PAGE_W,
        NAV_Y,
        PAGE_W,
        NAV_H,
    ]
}

/// Hit rect of the previous / next page arrow.
fn page_arrow(previous: bool) -> Rect {
    let x = if previous {
        page_nav_x()
    } else {
        page_nav_x() + ARROW_W + PAGE_W * PAGES as f32
    };
    [x, NAV_Y, ARROW_W, NAV_H]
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
    /// The file exists but its snapshot cannot be read; carries the reason so
    /// the card (and the save log) can say why instead of a bare "unavailable".
    Unavailable(String),
    Saved(Card),
}

pub(super) struct Archive {
    sections: HashMap<String, BTreeMap<u32, Section>>,
    page: usize,
    slots: [Slot; SLOTS_PER_PAGE],
    list: Vec<usize>,
    list_used: usize,
    scroll: usize,
    drag: Option<f32>,
    marker: settings_design::ValueMotion,
    page_hover: [f32; PAGES],
    arrow_hover: [f32; 2],
    /// Milliseconds since this page (or page of slots) was shown; drives the
    /// shared card stagger. Starts settled so a frame drawn before the first
    /// tick is complete rather than blank.
    enter_elapsed: f32,
    /// Focus wash amount per visible slot, eased with `motion::focus_blend`.
    focus: [f32; SLOTS_PER_PAGE],
    quick_focus: f32,
    quick: bool,
    resume: bool,
    branches: Option<BranchPage>,
    prompt: Option<Prompt>,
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
    /// Stage timings for the open in progress. Flushed on the first drawn frame.
    tracing: bool,
    trace: String,
    trace_origin: Option<Instant>,
    /// Microseconds spent inside `scene_picture` while building the current card.
    thumb_us: Cell<u128>,
    /// Pause "快速读取" snaps the load page open, then starts this slot's zoom.
    snap_open: bool,
    pending_zoom: Option<usize>,
    /// The zoom just filled the screen. `Action::Load` must enter the game, not start another zoom.
    delivering: bool,
}

impl Default for Archive {
    fn default() -> Self {
        Self {
            sections: HashMap::new(),
            page: 0,
            slots: Default::default(),
            list: (LIST_FIRST..=PAGES * SLOTS_PER_PAGE).collect(),
            list_used: 0,
            scroll: 0,
            drag: None,
            marker: Default::default(),
            page_hover: [0.; PAGES],
            arrow_hover: [0.; 2],
            enter_elapsed: f32::INFINITY,
            focus: [0.; SLOTS_PER_PAGE],
            quick_focus: 0.,
            quick: false,
            resume: false,
            branches: None,
            prompt: None,
            selection: None,
            last_click: None,
            fullscreen: false,
            zoom: None,
            confirm: None,
            confirm_accept: false,
            cards: HashMap::new(),
            stamps: HashMap::new(),
            tracing: false,
            trace: String::new(),
            trace_origin: None,
            thumb_us: Cell::new(0),
            snap_open: false,
            pending_zoom: None,
            delivering: false,
        }
    }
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
            ..Self::default()
        };
        for mut section in catalog.scenes {
            section.title = clannad_remake::local_content::title(&section.title);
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

    // Preserve 73–80, but do not materialize thousands of blanks for a sparse import.
    fn index_list(&mut self, mut occupied: BTreeSet<usize>, saving: bool) {
        let mut ids = occupied.split_off(&LIST_FIRST);
        self.list_used = ids.len();
        let base_end = PAGES * SLOTS_PER_PAGE;
        if saving && ids.last().is_some_and(|&last| last >= base_end) {
            let next = (base_end + 1..).find(|id| !ids.contains(id)).unwrap();
            ids.insert(next);
        }
        ids.extend(LIST_FIRST..=base_end);
        self.list = ids.into_iter().collect();
        self.scroll = self.scroll.min(self.max_scroll());
    }

    pub(super) fn confirming(&self) -> bool {
        // The winter overwrite dialog (`confirm`) and the upstream prompt are
        // one confirmation: arming either blocks the page the same way.
        self.prompt.is_some() || self.confirm.is_some()
    }

    fn is_list(&self) -> bool {
        self.page == LIST_PAGE || self.branches.is_some()
    }

    fn rows(&self) -> usize {
        if self.branches.is_some() {
            6
        } else {
            SLOTS_PER_PAGE
        }
    }

    fn max_scroll(&self) -> usize {
        self.list.len().saturating_sub(self.rows())
    }

    fn visible_slots(&self) -> [usize; SLOTS_PER_PAGE] {
        if self.is_list() {
            std::array::from_fn(|i| {
                if i < self.rows() {
                    self.list.get(self.scroll + i).copied().unwrap_or(0)
                } else {
                    0
                }
            })
        } else {
            std::array::from_fn(|i| self.page * SLOTS_PER_PAGE + 1 + i)
        }
    }

    fn thumb(&self) -> Option<Rect> {
        if self.confirming() || !self.is_list() || self.max_scroll() == 0 {
            return None;
        }
        let [x, y, w, h] = LIST_TRACK;
        let height = (h * self.rows() as f32 / self.list.len() as f32).max(28.);
        let top = y + (h - height) * self.scroll as f32 / self.max_scroll() as f32;
        Some([x, top, w, height])
    }

    fn card_rect(&self, index: usize) -> Rect {
        card_rect(index)
    }

    fn picture_rect(&self, index: usize) -> Rect {
        let [x, y, _, _] = self.card_rect(index);
        [x + 12., y + 11., PICTURE_W, PICTURE_H]
    }

    /// Where the card picture is actually drawn this frame: focus shift plus
    /// the entry rise. The slot zoom starts here so it does not jump.
    fn drawn_picture_rect(&self, index: usize) -> Rect {
        let mut rect = self.picture_rect(index);
        rect[0] += self.focus[index] * motion::page::FOCUS_SHIFT_PX;
        rect[1] += (1. - motion::stagger(self.enter_elapsed, index)) * motion::page::RISE_PX;
        rect
    }

    /// Restart the shared entry stagger (page shown, or page of slots turned).
    fn restart_entry(&mut self, animated: bool) {
        self.enter_elapsed = if animated { 0. } else { f32::INFINITY };
        self.focus = [0.; SLOTS_PER_PAGE];
        self.quick_focus = 0.;
    }

    fn tick_zoom(&mut self, delta: u64) -> Option<ZoomDone> {
        let zoom = self.zoom.as_mut()?;
        zoom.elapsed += delta as f32;
        let (phase, elapsed, saving, slot) = (zoom.phase, zoom.elapsed, zoom.saving, zoom.slot);
        match phase {
            ZoomPhase::Out if elapsed >= zoom_out_ms() => {
                if saving {
                    zoom.phase = ZoomPhase::Back;
                    zoom.elapsed = 0.;
                    Some(ZoomDone::Save(slot))
                } else {
                    // The picture has filled the screen. Drop it before the load runs so
                    // the next frame is the game and its dialogue, with no cover left up.
                    self.zoom = None;
                    Some(ZoomDone::Load(slot))
                }
            }
            ZoomPhase::Back if elapsed >= zoom_back_ms() => {
                self.zoom = None;
                None
            }
            _ => None,
        }
    }

    pub(super) fn tick_pages(
        &mut self,
        delta: u64,
        pointer: Option<(f32, f32)>,
        animated: bool,
        saving: bool,
    ) {
        self.marker
            .tick_duration(delta, animated, motion::page::content_ms() as u64);
        if animated {
            self.enter_elapsed = (self.enter_elapsed + delta as f32).min(10_000.);
        } else {
            self.enter_elapsed = f32::INFINITY;
        }
        let over = |rect: Rect| pointer.is_some_and(|point| contains(rect, point));
        for (page, hover) in self.page_hover.iter_mut().enumerate() {
            let target = if over(page_button(page)) { 1. } else { 0. };
            *hover = motion::focus_blend(*hover, target, delta as f32, animated);
        }
        for (index, hover) in self.arrow_hover.iter_mut().enumerate() {
            let target = if over(page_arrow(index == 0)) { 1. } else { 0. };
            *hover = motion::focus_blend(*hover, target, delta as f32, animated);
        }
        let visible = self.visible_slots();
        for index in 0..SLOTS_PER_PAGE {
            // Focus may land on any slot (empty and unavailable included);
            // only Enter is gated on Saved. `saving` no longer matters here.
            let _ = saving;
            let target =
                if visible[index] != 0
                    && (self.selection == Some(visible[index]) || over(card_rect(index)))
                {
                    1.
                } else {
                    0.
                };
            self.focus[index] =
                motion::focus_blend(self.focus[index], target, delta as f32, animated);
        }
        let quick_target = if self.selection == Some(0) || over(quick_load_control()) {
            1.
        } else {
            0.
        };
        self.quick_focus =
            motion::focus_blend(self.quick_focus, quick_target, delta as f32, animated);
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

    pub(super) fn arm_paused_quick_load(&mut self, slot: usize) {
        self.snap_open = true;
        self.pending_zoom = Some(slot);
    }

    pub(super) fn take_snap_open(&mut self) -> bool {
        std::mem::take(&mut self.snap_open)
    }

    pub(super) fn take_pending_zoom(&mut self) -> Option<usize> {
        self.pending_zoom.take()
    }

    pub(super) fn is_delivering(&self) -> bool {
        self.delivering
    }

    pub(super) fn set_delivering(&mut self, delivering: bool) {
        self.delivering = delivering;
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

fn card_rect(index: usize) -> Rect {
    let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
    [
        design::MARGIN + column * (CARD_W + CARD_GAP_X),
        CARDS_Y + row * (CARD_H + CARD_GAP_Y),
        CARD_W,
        CARD_H,
    ]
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
    ) -> Result<Card, String> {
        // Copy the recorded clock before `snapshot.direction` is moved below.
        let saved_at = snapshot.saved_at;
        let node = self
            .engine
            .node_by_id(&snapshot.node_id)
            .ok_or_else(|| format!("找不到节点 {}", snapshot.node_id))?;
        if snapshot.version != 1 {
            return Err(format!("存档版本 {} 不受支持", snapshot.version));
        }
        if snapshot.story_id != self.engine.story.id {
            return Err(format!("存档属于另一部作品（{}）", snapshot.story_id));
        }
        let primary = self.settings.text_mode.primary();
        let section = self.archive.section(node);
        let direction = match snapshot.direction {
            Some(saved) => {
                let saved = self
                    .director
                    .upgrade_snapshot(saved)
                    .map_err(|error| format!("演出状态升级失败：{error:#}"))?;
                self.director
                    .validate_snapshot(&saved, &node.id)
                    .map_err(|error| format!("演出状态校验失败：{error:#}"))?;
                saved
            }
            None => {
                // Node-only saves are restored by seeking. Use the same state for their cards.
                let mut replay = self.director.clone();
                replay
                    .seek(&node.id)
                    .map_err(|error| format!("节点定位失败：{error:#}"))?;
                replay.snapshot()
            }
        };
        let state = &direction.state;
        let thumb_started = Instant::now();
        // Store the thumbnail relative to its picture rect so a card reused at a
        // different position (the final tab scrolls) draws in the right card.
        let mut picture = scene_picture(
            node,
            state,
            direction.now_ms,
            [0., 0., PICTURE_W, PICTURE_H],
            0.5,
        );
        mark_thumbnails(&mut picture);
        let full = if with_full && self.archive.fullscreen {
            scene_picture(node, state, direction.now_ms, SCREEN, 0.5)
        } else {
            Vec::new()
        };
        // The grid stays on the 384 px thumbnail cache. The picture that grows to the
        // whole screen uses the scene textures, so the arrival is not a stretched blur.
        self.archive
            .thumb_us
            .set(self.archive.thumb_us.get() + thumb_started.elapsed().as_micros());
        // A branch card names the choices it returns to, not the spoken line.
        let branch = self.archive.branches.is_some() && slot != 0;
        let line = if branch {
            let mut replay = self.director.clone();
            replay
                .restore(direction.clone(), &node.id)
                .map_err(|error| format!("分支状态恢复失败：{error:#}"))?;
            let options = replay.choice_options();
            if options.is_empty() || snapshot.review {
                return Err("分支存档没有可回到的选择".into());
            }
            options
                .iter()
                .map(|option| {
                    let label = if primary == FontTarget::Japanese {
                        self.engine
                            .japanese_choice(option.text_id)
                            .unwrap_or(&option.text)
                    } else {
                        &option.text
                    };
                    format!("{label}{}", option.level_suffix(&state.flags))
                })
                .collect::<Vec<_>>()
                .join("　／　")
        } else {
            let line = text::source_text(node, primary);
            text::resolve_names(line, primary == FontTarget::Japanese, &state.flags).to_string()
        };
        let date = if section.is_some_and(|s| s.date == "prologue") {
            "序章"
        } else if state.date.starts_with("After Story") {
            &state.date
        } else {
            state.date.split('·').next().unwrap_or("").trim()
        };
        Ok(Card {
            picture,
            full,
            // The date shares its row with the saved-at stamp on the right.
            date: caption(date, 190., 15.),
            title: section.map_or_else(
                || format!("存档 {slot:02}"),
                |s| caption(&s.title, TEXT_W, 23.),
            ),
            line: caption(&line, TEXT_W, 16.),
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

    fn read_archive_slot(&mut self, slot: usize) -> Slot {
        let Some(path) = self.archive_path(slot) else {
            return Slot::Empty;
        };
        let started = Instant::now();
        self.archive.thumb_us.set(0);
        if self.archive.branches.is_none() {
            // The ranking clock lives in the file. The tail read does not parse the history.
            let recorded = read_saved_at(&path);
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
        }
        let entry = self.read_archive_file(&path, slot);
        if self.archive.tracing {
            let kind = match &entry {
                Slot::Saved(_) => "saved",
                Slot::Empty => "empty",
                Slot::Unavailable(_) => "unavailable",
            };
            let thumb = self.archive.thumb_us.get() as f64 / 1000.;
            self.trace(format!(
                "  parse slot {slot:02} {kind} {:.1} ms  thumbnails {thumb:.1} ms",
                ms_since(started)
            ));
        }
        entry
    }

    fn read_archive_file(&self, path: &std::path::Path, slot: usize) -> Slot {
        let meta = match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Slot::Unavailable("不是普通文件".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Slot::Empty,
            Err(error) => return Slot::Unavailable(format!("无法读取文件信息：{error}")),
        };
        // A zero-byte file is a leftover, not a damaged save.
        if meta.len() == 0 {
            return Slot::Empty;
        }
        let snapshot = match persistence::read_snapshot(path) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                let reason = format!("存档解析失败：{error:#}");
                self.append_save_log(&format!("slot {slot:02} unavailable: {reason}\n"));
                return Slot::Unavailable(reason);
            }
        };
        let saved_at = snapshot.saved_at;
        match self.archive_card(snapshot, slot, meta.modified().ok(), false) {
            Ok(card) => Slot::Saved(card),
            Err(reason) => {
                // The snapshot parsed; only the preview card failed. Show the
                // slot as saved with a placeholder picture and the reason,
                // and let a load attempt surface the real error — calling it
                // "unavailable" here misreported healthy saves as damaged.
                self.append_save_log(&format!(
                    "slot {slot:02} card degraded: {reason}\n"
                ));
                Slot::Saved(Card {
                    picture: Vec::new(),
                    full: Vec::new(),
                    date: String::new(),
                    title: format!("存档 {slot:02}"),
                    line: caption(&format!("预览不可用（{reason}），仍可尝试读取"), TEXT_W, 16.),
                    saved_at: saved_at
                        .map(|secs| std::time::UNIX_EPOCH + Duration::from_secs(secs))
                        .or(meta.modified().ok())
                        .map(|time| {
                            DateTime::<Local>::from(time)
                                .format("保存于  %Y.%m.%d   %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default(),
                })
            }
        }
    }

    fn newest_archive_slot(&mut self, occupied: &BTreeSet<usize>) -> Option<(usize, Slot)> {
        // Rank by the clock recorded inside the save, falling back to the file timestamp
        // for saves written before it existed. Account saves report no timestamps, so
        // ranking on mtime alone leaves every slot tied at 1970. Decode newest first so a
        // damaged or incompatible slot cannot hide an older readable save.
        // Every occupied slot counts, including imported ones past slot 80.
        self.archive
            .stamps
            .retain(|slot, _| occupied.contains(slot));
        let mut candidates = Vec::new();
        for &slot in occupied {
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
            // visit stalled the Switch for seconds. A changed file only yields the clock
            // from its tail; the full snapshot is parsed for the visible page.
            let stamp_started = Instant::now();
            let (recorded, cached) = match self.archive.stamps.get(&slot) {
                Some(&(l, m, recorded)) if l == len && m == modified => (recorded, true),
                _ => {
                    let recorded = read_saved_at(&path);
                    self.archive.stamps.insert(slot, (len, modified, recorded));
                    (recorded, false)
                }
            };
            if self.archive.tracing {
                self.trace(format!(
                    "  stamp slot {slot:02} {} {:.1} ms saved_at={}",
                    if cached { "cached" } else { "read" },
                    ms_since(stamp_started),
                    recorded
                        .map(|secs| secs.to_string())
                        .unwrap_or_else(|| "none".into())
                ));
            }
            candidates.push((std::cmp::Reverse((recorded, modified)), slot));
        }
        candidates.sort_unstable();
        candidates.into_iter().find_map(|(_, slot)| {
            let entry = self.read_archive_slot(slot);
            matches!(entry, Slot::Saved(_)).then_some((slot, entry))
        })
    }

    pub(super) fn open_archive(&mut self) {
        let started = Instant::now();
        self.begin_archive_trace(started);
        self.clear_archive_confirm();
        self.archive.prompt = None;
        self.archive.zoom = None;
        self.remember_visible_cards();
        self.archive.branches = None;
        let listed = Instant::now();
        let occupied: BTreeSet<usize> = clannad_legacy::apply::occupied_slots(&self.save_dir)
            .into_iter()
            .filter(|&slot| {
                std::fs::metadata(self.slot(slot)).is_ok_and(|meta| meta.len() > 0)
            })
            .collect();
        self.trace(format!(
            "directory_listing {:.1} ms  files {}",
            ms_since(listed),
            occupied.len()
        ));
        let saving = self.view == View::Save;
        let ranked = Instant::now();
        let latest = if saving {
            None
        } else {
            self.newest_archive_slot(&occupied)
        };
        self.trace(format!("rank_newest {:.1} ms", ms_since(ranked)));
        let target = if saving {
            (1..).find(|id| !occupied.contains(id)).unwrap()
        } else {
            latest.as_ref().map_or(1, |(id, _)| *id)
        };
        self.archive.index_list(occupied, saving);
        self.archive.scroll = self.archive.list.binary_search(&target).map_or(0, |i| {
            i.saturating_sub(SLOTS_PER_PAGE / 2)
                .min(self.archive.max_scroll())
        });
        self.archive.page = ((target - 1) / SLOTS_PER_PAGE).min(LIST_PAGE);
        self.archive.marker.snap(self.archive.page as f32);
        self.archive.page_hover.fill(0.);
        self.archive.arrow_hover.fill(0.);
        self.archive.drag = None;
        self.archive.quick = self.slot(0).is_file();
        self.archive.resume = self.resume_path().is_file();
        self.archive
            .restart_entry(!self.settings.no_window_animation);
        let built = Instant::now();
        self.refresh_archive(latest.into_iter().collect());
        // Preselect the slot the page opened on (newest save / first free).
        if self.archive.visible_slots().contains(&target) {
            self.archive.selection = Some(target);
        }
        self.trace(format!(
            "build_visible_page {:.1} ms  page {}",
            ms_since(built),
            self.archive.page + 1
        ));
        self.trace(format!(
            "open_archive_total {:.1} ms  (first frame still pending)",
            ms_since(started)
        ));
        self.archive.trace_origin = Some(started);
    }

    fn begin_archive_trace(&mut self, started: Instant) {
        let view = match self.view {
            View::Save => "save",
            View::Load => "load",
            _ => "archive",
        };
        self.archive.tracing = true;
        self.archive.trace = format!(
            "\n== {view} page {} ==\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        );
        self.archive.trace_origin = Some(started);
    }

    fn trace(&mut self, line: String) {
        if self.archive.tracing {
            self.archive.trace.push_str(&line);
            self.archive.trace.push('\n');
        }
    }

    fn append_save_log(&self, text: &str) {
        let path = save_open_log_path(&self.save_dir);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut file = match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(_) => return,
        };
        use std::io::Write;
        let _ = file.write_all(text.as_bytes());
    }

    fn flush_archive_trace(&mut self) {
        if !self.archive.tracing {
            return;
        }
        self.archive.tracing = false;
        let text = std::mem::take(&mut self.archive.trace);
        self.append_save_log(&text);
    }

    fn remember_visible_cards(&mut self) {
        if self.archive.branches.is_some() {
            return;
        }
        let visible = self.archive.visible_slots();
        for (slot, entry) in visible
            .into_iter()
            .zip(std::mem::take(&mut self.archive.slots))
        {
            self.archive.cards.insert(slot, entry);
        }
    }

    /// A cached card is reusable when the file's length and mtime still match the
    /// stamp recorded at the last read. Missing files stay Empty without a stat storm.
    fn cached_slot(&mut self, slot: usize) -> Option<Slot> {
        if self.archive.branches.is_some() {
            return None;
        }
        let cached = self.archive.cards.get(&slot)?;
        let stamp = self.archive.stamps.get(&slot).copied();
        let meta = std::fs::metadata(self.slot(slot)).ok();
        let fresh = match (cached, meta, stamp) {
            (Slot::Empty, None, None) => true,
            (Slot::Saved(_) | Slot::Unavailable(_), Some(meta), Some((len, modified, _))) => {
                meta.is_file() && meta.len() == len && meta.modified().ok() == modified
            }
            _ => false,
        };
        fresh.then(|| self.archive.cards.remove(&slot).unwrap_or_default())
    }

    fn refresh_archive(&mut self, mut cached: Vec<(usize, Slot)>) {
        // Where the focus sat before the refresh, so a page turn or scroll
        // keeps it (same slot when still visible, else the same card index)
        // instead of dropping it and killing the direction keys.
        let previous_index = self.archive.selection.and_then(|slot| {
            self.archive
                .visible_slots()
                .iter()
                .position(|&id| id == slot)
        });
        self.archive.slots = self.archive.visible_slots().map(|slot| {
            if slot == 0 {
                Slot::Empty
            } else if let Some(pos) = cached.iter().position(|(id, _)| *id == slot) {
                cached.swap_remove(pos).1
            } else {
                self.cached_slot(slot)
                    .unwrap_or_else(|| self.read_archive_slot(slot))
            }
        });
        // Cards scrolled out of the window stay cached for the way back.
        if self.archive.branches.is_none() {
            for (slot, entry) in cached {
                self.archive.cards.insert(slot, entry);
            }
        }
        self.archive.quick = self.slot(0).is_file();
        self.archive.resume = self.resume_path().is_file();
        // Discard stale hit targets until the next frame has drawn the new cards.
        self.buttons.clear();
        let visible = self.archive.visible_slots();
        self.archive.selection = match self.archive.selection {
            Some(slot) if visible.contains(&slot) => Some(slot),
            _ => previous_index
                .and_then(|index| visible.get(index).copied())
                .filter(|&slot| slot != 0)
                .or_else(|| visible.iter().copied().find(|&slot| slot != 0)),
        };
        self.archive.cancel_double_click();
    }

    fn scroll_archive_to(&mut self, offset: usize) {
        if self.archive.confirming() || !self.archive.is_list() {
            return;
        }
        let offset = offset.min(self.archive.max_scroll());
        if offset != self.archive.scroll {
            let visible = self.archive.visible_slots();
            let cached = visible
                .into_iter()
                .zip(std::mem::take(&mut self.archive.slots))
                .collect();
            self.archive.scroll = offset;
            self.refresh_archive(cached);
        }
    }

    pub(super) fn scroll_archive(&mut self, rows: isize) {
        self.scroll_archive_to(self.archive.scroll.saturating_add_signed(rows));
    }

    pub(super) fn start_archive_drag(&mut self) -> bool {
        self.archive.drag = None;
        if !matches!(self.view, View::Save | View::Load)
            || !self.menu.pointer_ready()
            || self.archive.zoom.is_some()
            || self.archive.confirm.is_some()
        {
            return false;
        }
        let Some(thumb) = self.archive.thumb() else {
            return false;
        };
        let point = self.menu.local_point(false, self.cursor);
        if !contains(LIST_TRACK, point) {
            return false;
        }
        self.archive.cancel_double_click();
        self.archive.drag = Some(if contains(thumb, point) {
            point.1 - thumb[1]
        } else {
            thumb[3] / 2.
        });
        self.archive_drag(self.cursor);
        true
    }

    pub(super) fn archive_drag(&mut self, pointer: (f32, f32)) {
        if let (Some(grab), Some(thumb)) = (self.archive.drag, self.archive.thumb()) {
            let y = self.menu.local_point(false, pointer).1;
            let ratio = ((y - grab - LIST_TRACK[1]) / (LIST_TRACK[3] - thumb[3])).clamp(0., 1.);
            self.scroll_archive_to((ratio * self.archive.max_scroll() as f32).round() as usize);
        }
    }

    pub(super) fn end_archive_drag(&mut self) -> bool {
        self.archive.drag.take().is_some()
    }

    pub(super) fn set_archive_page(&mut self, page: usize) {
        if matches!(self.view, View::Save | View::Load)
            && self.archive.branches.is_none()
            && page < PAGES
            && page != self.archive.page
            && self.archive.zoom.is_none()
            && !self.archive.confirming()
        {
            if self.settings.no_window_animation {
                self.archive.marker.snap(page as f32);
            } else {
                self.archive
                    .marker
                    .select(self.archive.page as f32, page as f32);
            }
            // Keep this page's cards for the rest of the visit.
            let visible = self.archive.visible_slots();
            for (slot, entry) in visible
                .into_iter()
                .zip(std::mem::take(&mut self.archive.slots))
            {
                self.archive.cards.insert(slot, entry);
            }
            self.archive.page = page;
            self.archive
                .restart_entry(!self.settings.no_window_animation);
            self.archive.drag = None;
            // Discard old hit targets until the next frame builds this page's targets.
            self.buttons.clear();
            self.refresh_archive(Vec::new());
        }
    }

    pub(super) fn update_archive_slot(&mut self, slot: usize) {
        self.archive.stamps.remove(&slot);
        self.archive.cards.remove(&slot);
        let visible = self.archive.visible_slots();
        if let Some(index) = visible.iter().position(|&id| id == slot) {
            if self.archive.page == LIST_PAGE && matches!(self.archive.slots[index], Slot::Empty) {
                self.archive
                    .index_list(clannad_legacy::apply::occupied_slots(&self.save_dir), true);
                self.refresh_archive(Vec::new());
            } else {
                self.archive.slots[index] = self.read_archive_slot(slot);
            }
            self.archive.selection = Some(slot);
        }
    }

    /// Advance the page rail and the slot zoom; run the save or load the zoom was for.
    pub(super) fn tick_archive(&mut self, delta: u64) {
        let pointer = self
            .menu
            .pointer_ready()
            .then(|| self.menu.local_point(false, self.cursor));
        self.archive.tick_pages(
            delta,
            pointer,
            !self.settings.no_window_animation,
            self.view == View::Save,
        );
        match self.archive.tick_zoom(delta) {
            Some(ZoomDone::Save(slot)) => self.save(slot),
            Some(ZoomDone::Load(slot)) => {
                let started = Instant::now();
                self.append_save_log(&format!(
                    "zoom_full slot {slot:02} {}\n",
                    chrono::Local::now().format("%H:%M:%S")
                ));
                // The cover is already gone. Deliver the load without starting a second zoom.
                self.archive.set_delivering(true);
                let _ = self.perform(Action::Load(slot));
                self.archive.set_delivering(false);
                self.append_save_log(&format!("restore {:.1} ms\n", ms_since(started)));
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
        matches!(self.view, View::Save | View::Load)
            && !self.menu.closing()
            && self.menu.amount >= 1.
            && self.menu.pointer_ready()
            && self.menu.local_rect(false, SCREEN) == SCREEN
    }

    fn zoom_page_settled(&self) -> bool {
        self.menu.pointer_ready() && self.menu.local_rect(false, SCREEN) == SCREEN
    }

    fn zoom_allowed(&self, slot: usize) -> bool {
        self.archive.fullscreen
            && !self.settings.no_window_animation
            && self.zoom_page_settled()
            && (slot == 0 || self.archive.visible_slots().contains(&slot))
    }

    /// Full-screen scene quads for a slot, including the quick-save slot which has no card.
    fn fullscreen_picture(&self, snapshot: Snapshot) -> Option<Vec<Quad>> {
        let card = self.archive_card(snapshot, 1, None, true).ok()?;
        (!card.full.is_empty()).then_some(card.full)
    }

    fn zoom_picture_and_origin(&mut self, slot: usize) -> Option<(Rect, Vec<Quad>)> {
        if slot == 0 {
            let snap = persistence::read_snapshot(&self.slot(0)).ok()?;
            return self
                .fullscreen_picture(snap)
                .map(|picture| (quick_zoom_origin(), picture));
        }
        self.ensure_full_picture(slot);
        let visible = self.archive.visible_slots();
        if !visible.contains(&slot) {
            return None;
        }
        let index = visible.iter().position(|&id| id == slot)?;
        match &self.archive.slots[index] {
            Slot::Saved(card) if !card.full.is_empty() => {
                Some((self.archive.drawn_picture_rect(index), card.full.clone()))
            }
            _ => None,
        }
    }

    /// Start the slot zoom when the load page can sit behind it. Pause's quick load
    /// snaps that page open first. Returns true when this call owns the load.
    pub(super) fn try_begin_zoom_load(&mut self, slot: usize) -> bool {
        if self.archive.is_delivering()
            || !self.archive.fullscreen
            || self.settings.no_window_animation
            || !self.slot(slot).is_file()
        {
            return false;
        }
        if self.view == View::Pause && slot == 0 {
            self.navigation.push(View::Pause);
            self.archive.arm_paused_quick_load(slot);
            self.view = View::Load;
            return true;
        }
        if self.view == View::Load && self.zoom_page_settled() {
            self.archive_load(slot);
            return true;
        }
        false
    }

    /// Save from the archive: on the full-screen page the slot first grows to the screen.
    fn slot_occupied(&self, slot: usize) -> bool {
        let visible = self.archive.visible_slots();
        if let Some(index) = visible.iter().position(|&id| id == slot) {
            return !matches!(self.archive.slots[index], Slot::Empty);
        }
        self.slot(slot).is_file()
    }

    pub(super) fn archive_confirmation_open(&self) -> bool {
        self.archive.confirming()
    }

    pub(super) fn clear_archive_confirm(&mut self) -> bool {
        let cleared = self.archive.confirm.take().is_some();
        self.archive.prompt = None;
        self.archive.confirm_accept = false;
        if cleared {
            self.buttons.clear();
        }
        cleared
    }

    /// Answer whichever confirmation is open: the winter overwrite dialog
    /// (also armed as an upstream prompt) or a load/branch/resume prompt.
    pub(super) fn decide_archive(&mut self, accept: bool) {
        if self.archive.confirm.is_some() {
            if accept {
                self.confirm_archive_save();
            } else {
                self.clear_archive_confirm();
            }
        } else {
            self.archive_decide(accept);
        }
    }

    pub(super) fn archive_save(&mut self, slot: usize) {
        if self.archive.zoom.is_some() || self.archive.confirming() {
            return;
        }
        if self.view == View::Save && slot != 0 && self.slot_occupied(slot) {
            self.archive.confirm = Some(slot);
            self.archive.confirm_accept = false;
            self.archive.selection = Some(slot);
            self.buttons.clear();
            // Arm the upstream prompt for the same slot, so ArchiveDecide and
            // the winter dialog answer one confirmation, not two.
            self.request_archive(slot);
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
            from: self.archive.drawn_picture_rect(
                self.archive
                    .visible_slots()
                    .iter()
                    .position(|&id| id == slot)
                    .unwrap_or((slot - 1) % SLOTS_PER_PAGE),
            ),
            picture,
            lines: Vec::new(),
            phase: ZoomPhase::Out,
            elapsed: 0.,
        });
    }

    fn ensure_full_picture(&mut self, slot: usize) {
        let visible = self.archive.visible_slots();
        let Some(index) = visible.iter().position(|&id| id == slot) else {
            return;
        };
        let missing =
            matches!(&self.archive.slots[index], Slot::Saved(card) if card.full.is_empty());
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
        let Ok(card) = self.archive_card(snap, slot, meta.modified().ok(), true) else {
            return;
        };
        if let Slot::Saved(existing) = &mut self.archive.slots[index] {
            existing.full = card.full;
        }
    }

    pub(super) fn archive_load(&mut self, slot: usize) {
        if self.archive.zoom.is_some() {
            return;
        }
        let picture = if self.zoom_allowed(slot) {
            self.zoom_picture_and_origin(slot)
        } else {
            None
        };
        let Some((from, mut picture)) = picture else {
            self.append_save_log(&format!(
                "\n== enter game slot {slot:02} {} ==\nload_immediate no zoom picture\n",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
            ));
            self.load(slot);
            return;
        };
        let started = Instant::now();
        self.append_save_log(&format!(
            "\n== enter game slot {slot:02} {} ==\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        ));
        let lines = self.saved_dialogue_lines(slot, &mut picture);
        // Decode voice, music and the scene's loops now, with the picture, so playback
        // is already running on the first frame of the zoom instead of after it.
        let priming = Instant::now();
        self.prime_loaded_audio(slot);
        self.append_save_log(&format!(
            "prime_audio {:.1} ms\nzoom_started {:.1} ms\n",
            ms_since(priming),
            ms_since(started)
        ));
        self.archive.selection = Some(slot);
        self.archive.zoom = Some(Zoom {
            slot,
            saving: false,
            from,
            picture,
            lines,
            phase: ZoomPhase::Out,
            elapsed: 0.,
        });
    }

    /// The saved line's dialogue box, laid out on the full screen so it scales
    /// inside the growing slot. Page chrome is not part of this picture.
    fn saved_dialogue_lines(
        &self,
        slot: usize,
        picture: &mut Vec<Quad>,
    ) -> Vec<crate::render::Text> {
        let Ok(saved) = persistence::read_snapshot(&self.slot(slot)) else {
            return Vec::new();
        };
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
            let name_width = if self.settings.text_mode.bilingual() {
                330.
            } else {
                200.
            };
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
        if self.view != View::Load || self.archive.zoom.is_some() || self.archive.confirming() {
            return;
        }
        if slot != 0
            && !self
                .archive
                .visible_slots()
                .iter()
                .position(|&id| id == slot)
                .is_some_and(|index| matches!(self.archive.slots[index], Slot::Saved(_)))
        {
            // Empty / unavailable: focus it, never try to load it.
            self.archive.selection = Some(slot);
            self.archive.cancel_double_click();
            return;
        }
        if slot == 0 && !self.archive.fullscreen {
            self.request_archive(0);
        } else if (slot == 0 || self.archive.visible_slots().contains(&slot))
            && self
                .archive
                .activate_on_second_click(slot, Instant::now(), self.cursor)
        {
            if self.archive.branches.is_some() || !self.archive.fullscreen {
                self.request_archive(slot);
            } else {
                self.archive_load(slot);
            }
        }
    }

    fn move_archive_list(&mut self, backwards: bool) {
        let rows = self.archive.rows().min(self.archive.list.len());
        if rows == 0 {
            return;
        }
        let step = if backwards { -1 } else { 1 };
        let next = match self
            .archive
            .selection
            .and_then(|id| self.archive.list.binary_search(&id).ok())
        {
            Some(index) => index.checked_add_signed(step),
            None => Some(self.archive.scroll + if backwards { rows - 1 } else { 0 }),
        };
        while let Some(index) = next.filter(|&i| i < self.archive.list.len()) {
            if index < self.archive.scroll {
                self.scroll_archive_to(index);
            } else if index >= self.archive.scroll + rows {
                self.scroll_archive_to(index + 1 - rows);
            }
            // Focus may land on any slot; Enter alone is gated on Saved.
            self.archive.selection = Some(self.archive.list[index]);
            break;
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
                // Cancel is the leading button. Overwrite is trailing, matching the
                // shared confirmation dialog. Up/Down follow that same row.
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => {
                    self.archive.confirm_accept = false;
                    return Some(Signal::None);
                }
                Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown) => {
                    self.archive.confirm_accept = true;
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
        if self.archive.confirming() {
            return self.archive_prompt_key(key);
        }
        let list = self.archive.is_list();
        let rows = self.archive.rows() as isize;
        match key {
            Key::Named(NamedKey::Tab) if self.view == View::Load => {
                self.archive_mode(self.archive.branches.is_none());
            }
            Key::Named(NamedKey::Home) if list => self.scroll_archive_to(0),
            Key::Named(NamedKey::End) if list => self.scroll_archive_to(self.archive.max_scroll()),
            Key::Named(NamedKey::PageUp) if list && self.archive.scroll > 0 => {
                self.scroll_archive(-rows);
            }
            Key::Named(NamedKey::PageDown) if list => self.scroll_archive(rows),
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
                    } else if self
                        .archive
                        .visible_slots()
                        .iter()
                        .position(|&id| id == slot)
                        .is_some_and(|index| {
                            matches!(self.archive.slots[index], Slot::Saved(_))
                        })
                    {
                        if self.archive.branches.is_some() || !self.archive.fullscreen {
                            self.request_archive(slot);
                        } else {
                            self.archive_load(slot);
                        }
                    }
                    // Empty / unavailable slot on the load page: Enter does nothing.
                }
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) if list => {
                self.move_archive_list(true)
            }
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight | NamedKey::Tab) if list => {
                self.move_archive_list(false)
            }
            Key::Named(
                k @ (NamedKey::ArrowRight
                | NamedKey::ArrowLeft
                | NamedKey::ArrowDown
                | NamedKey::ArrowUp
                | NamedKey::Tab),
            ) => {
                let visible = self.archive.visible_slots();
                // Focus may land on any slot, saved or not.
                let available = |index: usize| visible[index] != 0;
                let current = self
                    .archive
                    .selection
                    .and_then(|slot| visible.iter().position(|&id| id == slot));
                let offset: i32 = match k {
                    NamedKey::ArrowLeft => -1,
                    NamedKey::ArrowUp => -(COLUMNS as i32),
                    NamedKey::ArrowDown => COLUMNS as i32,
                    _ => 1,
                };
                let first = current.map_or(0, |index| {
                    (index as i32 + offset).rem_euclid(SLOTS_PER_PAGE as i32) as usize
                });
                let direction = if offset < 0 { SLOTS_PER_PAGE - 1 } else { 1 };
                self.archive.selection = (0..SLOTS_PER_PAGE)
                    .map(|n| (first + n * direction) % SLOTS_PER_PAGE)
                    .find(|&index| available(index))
                    .map(|index| visible[index]);
            }
            _ => return None,
        }
        self.archive.cancel_double_click();
        Some(Signal::None)
    }

    /// The page background: one opaque sheet of ivory paper over the whole
    /// canvas, desktop and Switch alike, with a hairline letter frame inside
    /// the edge. The paper rect runs past the canvas so its rounded corners
    /// never show the (skipped) stage when the page is settled.
    fn archive_surface(&mut self, f: &mut Frame) {
        design::paper(f, [-24., -24., 1328., 768.], 1.);
        design::rounded(
            f,
            [18., 16., 1244., 688.],
            design::tint(design::RULE, 0.55),
            14.,
            1.,
        );
    }

    pub(super) fn draw_archive(&mut self, f: &mut Frame) {
        let draw_started = Instant::now();
        let timing_frame = self.archive.tracing && self.archive.trace_origin.is_some();
        self.archive_surface(f);
        let saving = self.view == View::Save;
        let branch = self.archive.branches.is_some();
        let pointer = self.menu.local_point(false, self.cursor);
        let animated = !self.settings.no_window_animation;
        let ink = |rgb: [u8; 3], alpha: f32| {
            design::ink_alpha([rgb[0], rgb[1], rgb[2], 255], alpha)
        };

        // Header: serif title, roman SAVE / LOAD caption, hairline below.
        design::page_header(
            f,
            "archive",
            if saving { "保存故事" } else { "读取存档" },
            if saving { "SAVE" } else { "LOAD" },
            design::MARGIN,
            32.,
            1280. - design::MARGIN * 2.,
            1.,
        );
        // Keep the long-standing heading id the zoom tests look for.
        if let Some(title) = f.text.iter_mut().find(|t| t.id == "archive_title") {
            title.id = "panel_heading".into();
        }
        f.styled_text(
            "archive_hint",
            if branch {
                "保留最近 10 次选择前的进度，读取后可重新选择。"
            } else {
                match (
                    saving,
                    self.archive.fullscreen,
                    self.archive.thumb().is_some(),
                ) {
                    (true, _, true) => "上下滚动浏览，选择槽位保存。",
                    (false, true, true) => "上下滚动浏览，选中后再按一次读取。",
                    (false, false, true) => "上下滚动浏览，双击存档读取。",
                    (true, false, false) => "单击槽位，保存当前画面。",
                    (true, true, false) => "选择槽位，保存当前画面。",
                    (false, false, false) => "单击选中，双击读取。",
                    (false, true, false) => "选中后再按一次读取。",
                }
            },
            [756., 78., 460., 26.],
            15.,
            design::MUTED,
            TextStyle {
                right_aligned: true,
                ..Default::default()
            },
        );
        // Back, top-right: a quiet chevron on the paper, wash on hover.
        let back = [1168., 26., 48., 48.];
        if contains(back, pointer) {
            design::focus_wash(f, back, 1., 1.);
        }
        f.styled_text(
            "archive_back",
            "←",
            [back[0], back[1] + 8., back[2], 34.],
            24.,
            design::INK,
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );
        self.buttons.push(Button {
            rect: back,
            action: Action::Back,
        });

        // Upstream entries on the same paper: manual / branch tabs, resume,
        // and read-selected. Quick save/load keeps its bottom-right control.
        if !saving {
            let entries: [(&str, &str, Rect, Option<Action>, bool); 4] = [
                (
                    "archive_manual",
                    "普通存档",
                    [756., 106., 104., 28.],
                    Some(Action::ArchiveMode(false)),
                    !branch,
                ),
                (
                    "archive_auto",
                    "自动存档",
                    [868., 106., 104., 28.],
                    Some(Action::ArchiveMode(true)),
                    branch,
                ),
                (
                    "archive_resume",
                    "继续上次",
                    [980., 106., 104., 28.],
                    self.archive.resume.then_some(Action::Continue),
                    false,
                ),
                (
                    "archive_read",
                    "读取存档",
                    [1092., 106., 124., 28.],
                    self.archive.selection.map(|_| Action::ArchiveRead),
                    false,
                ),
            ];
            for (id, label, rect, action, active) in entries {
                if id == "archive_resume" && action.is_none() {
                    continue;
                }
                design::rounded(
                    f,
                    rect,
                    design::tint(design::mix(design::PAPER, [255, 255, 255], 0.55), 1.),
                    8.,
                    0.,
                );
                design::rounded(
                    f,
                    rect,
                    design::tint(if active { design::ACCENT } else { design::RULE }, 1.),
                    8.,
                    if active { 2. } else { 1. },
                );
                if action.is_some() && contains(rect, pointer) {
                    design::focus_wash(f, rect, 1., 1.);
                }
                f.styled_text(
                    id,
                    label,
                    [rect[0], rect[1] + 3., rect[2], 24.],
                    15.,
                    if action.is_some() {
                        design::INK
                    } else {
                        design::ink_alpha(design::MUTED, 0.6)
                    },
                    TextStyle {
                        centered: true,
                        weight: if active {
                            Weight::BOLD
                        } else {
                            Weight::MEDIUM
                        },
                        ..Default::default()
                    },
                );
                if let Some(action) = action {
                    self.buttons.push(Button { rect, action });
                }
            }
            if branch && self.archive.list.is_empty() {
                f.styled_text(
                    "archive_empty",
                    "作出剧情选择后，可以在这里回到选择前。",
                    [150., 332., 980., 44.],
                    20.,
                    design::MUTED,
                    TextStyle {
                        centered: true,
                        ..Default::default()
                    },
                );
            }
        }

        // Slot cards: 2 columns x 4 rows, thumbnail left, letter text right.
        // Entry is the shared stagger (rise + fade); focus is the shared wash
        // plus a small rightward shift. Hit rects stay at the resting layout.
        let focus = self.archive.focus;
        let enter_elapsed = self.archive.enter_elapsed;
        let press_scales: Vec<f32> = self
            .archive
            .visible_slots()
            .iter()
            .map(|&slot| {
                let action = if saving {
                    Action::Save(slot)
                } else {
                    Action::PickArchive(slot)
                };
                self.touch_press_scale(&action, CARD_W)
            })
            .collect();
        for (index, (slot, entry)) in self
            .archive
            .visible_slots()
            .iter()
            .copied()
            .zip(&self.archive.slots)
            .enumerate()
        {
            if slot == 0 {
                continue;
            }
            let rect = card_rect(index);
            let drawn_at = (f.quads.len(), f.text.len());
            let filled = matches!(entry, Slot::Saved(_));
            // Every card is a hit target so focus can land anywhere; the
            // action itself gates loading on Saved (pick_archive / Enter).
            let enabled = true;
            let _ = saving;
            let progress = if animated {
                motion::stagger(enter_elapsed, index)
            } else {
                1.
            };
            let dx = focus[index] * motion::page::FOCUS_SHIFT_PX;
            let dy = (1. - progress) * motion::page::RISE_PX;
            let card = [rect[0] + dx, rect[1] + dy, rect[2], rect[3]];
            let [x, y, w, h] = card;
            let alpha = progress;
            if filled {
                // A slightly lighter leaf on the paper, hairline rim.
                design::rounded(
                    f,
                    card,
                    design::tint(design::mix(design::PAPER, [255, 255, 255], 0.55), alpha),
                    design::RADIUS,
                    0.,
                );
            } else {
                design::well(f, card, alpha);
            }
            design::rounded(
                f,
                card,
                design::tint(design::RULE, alpha),
                design::RADIUS,
                1.,
            );
            design::focus_wash(f, card, focus[index], alpha);

            let picture = [x + 12., y + 11., PICTURE_W, PICTURE_H];
            let tx = x + TEXT_DX;
            if let Slot::Saved(saved) = entry
                && !saved.picture.is_empty()
            {
                for quad in &saved.picture {
                    let mut quad = quad.clone();
                    quad.rect[0] += picture[0];
                    quad.rect[1] += picture[1];
                    quad.pivot[0] += picture[0];
                    quad.pivot[1] += picture[1];
                    quad.tint[3] *= alpha;
                    quad.bottom_tint[3] *= alpha;
                    f.quads.push(quad);
                }
            } else {
                design::rounded(
                    f,
                    picture,
                    design::tint(design::PAPER, alpha * 0.55),
                    6.,
                    0.,
                );
                // A degraded Saved card (preview failed) gets the placeholder
                // picture and mark only; its title/line draw below as usual.
                let degraded = matches!(entry, Slot::Saved(_));
                let (mark, label, note) = match (entry, saving) {
                    (Slot::Unavailable(reason), _) => {
                        ("—", "存档不可用", caption(reason, TEXT_W, 15.))
                    }
                    (Slot::Saved(_), _) => ("—", "", String::new()),
                    (_, true) => ("＋", "存到这里", "把这一刻写进信纸".to_string()),
                    _ => ("—", "空位", "这一页还没有故事".to_string()),
                };
                f.styled_text(
                    format!("slot_{slot}_mark"),
                    mark,
                    [picture[0], picture[1] + 26., picture[2], 40.],
                    28.,
                    if saving {
                        ink(design::ACCENT, alpha)
                    } else {
                        design::ink_alpha(design::MUTED, alpha)
                    },
                    TextStyle {
                        centered: true,
                        ..Default::default()
                    },
                );
                if !degraded {
                f.styled_text(
                    format!("slot_{slot}_name"),
                    label,
                    [tx, y + 34., TEXT_W, 32.],
                    20.,
                    design::ink_alpha(design::MUTED, alpha),
                    TextStyle {
                        weight: Weight::SEMIBOLD,
                        ..Default::default()
                    },
                );
                f.text(
                    format!("slot_{slot}_body"),
                    note,
                    [tx, y + 76., TEXT_W, 24.],
                    15.,
                    design::ink_alpha(design::MUTED, alpha * 0.85),
                );
                }
            }
            design::rounded(
                f,
                picture,
                design::tint(design::RULE, alpha * 0.8),
                6.,
                1.,
            );
            // Slot number chip on the thumbnail corner; it widens past slot 99.
            let number = format!("{slot:02}");
            let chip_w = (number.len() as f32 * 9. + 14.).max(36.);
            let chip = [picture[0] + 6., picture[1] + 6., chip_w, 22.];
            design::rounded(f, chip, design::tint(design::PAPER, alpha * 0.92), 6., 0.);
            f.styled_text(
                format!("slot_{slot}_number"),
                number,
                [chip[0], chip[1] + 2., chip[2], 20.],
                13.,
                design::ink_alpha(design::INK, alpha),
                TextStyle {
                    centered: true,
                    tracking: 1.,
                    ..Default::default()
                },
            );
            f.text.last_mut().unwrap().set_fixed_font(design::ROMAN);

            if let Slot::Saved(saved) = entry {
                f.styled_text(
                    format!("slot_{slot}_date"),
                    &saved.date,
                    [tx, y + 12., 190., 22.],
                    15.,
                    ink(design::PINE, alpha),
                    TextStyle {
                        weight: Weight::MEDIUM,
                        tracking: 1.,
                        ..Default::default()
                    },
                );
                f.styled_text(
                    format!("slot_{slot}_time"),
                    &saved.saved_at,
                    [tx + 150., y + 14., TEXT_W - 150., 20.],
                    13.,
                    design::ink_alpha(design::MUTED, alpha),
                    TextStyle {
                        right_aligned: true,
                        ..Default::default()
                    },
                );
                f.styled_text(
                    format!("slot_{slot}_name"),
                    &saved.title,
                    [tx, y + 36., TEXT_W, 32.],
                    23.,
                    design::ink_alpha(design::INK, alpha),
                    TextStyle {
                        weight: Weight::SEMIBOLD,
                        ..Default::default()
                    },
                );
                f.text.last_mut().unwrap().set_fixed_font(design::SERIF);
                design::rule(f, tx, y + 72., TEXT_W, alpha * 0.8);
                f.game_text(
                    format!("slot_{slot}_body"),
                    &saved.line,
                    [tx, y + 78., TEXT_W, 24.],
                    16.,
                    design::ink_alpha(design::MUTED, alpha),
                );
            }
            if enabled {
                let action = if saving {
                    Action::Save(slot)
                } else {
                    Action::PickArchive(slot)
                };
                self.buttons.push(Button {
                    rect,
                    action,
                });
                super::touch::shrink_drawn(
                    f,
                    drawn_at,
                    [x + w * 0.5, y + h * 0.5],
                    press_scales[index],
                );
            }
        }

        // Final-tab scrollbar: hairline track in the right paper margin with an
        // accent thumb (dragging lives in start_archive_drag / archive_drag).
        if let Some([x, y, w, h]) = self.archive.thumb() {
            let center = x + w / 2.;
            let active = self.archive.drag.is_some() || contains(LIST_TRACK, pointer);
            let width = if active { 8. } else { 5. };
            design::rounded(
                f,
                [center - 2., LIST_TRACK[1], 4., LIST_TRACK[3]],
                design::tint(design::RULE, 0.7),
                2.,
                0.,
            );
            design::rounded(
                f,
                [center - width / 2., y, width, h],
                design::tint(design::ACCENT, if active { 1. } else { 0.75 }),
                width / 2.,
                0.,
            );
            f.styled_text(
                "archive_position",
                format!(
                    "第 {}–{} 个，共 {} 个",
                    self.archive.scroll + 1,
                    (self.archive.scroll + self.archive.rows()).min(self.archive.list.len()),
                    self.archive.list.len()
                ),
                [design::MARGIN, 106., 300., 24.],
                15.,
                design::MUTED,
                TextStyle::default(),
            );
        }

        // Bottom strip: count left, page numbers centre, quick control right.
        let count = if branch {
            format!("分支存档   {} / 10", self.archive.list.len())
        } else if self.archive.page == LIST_PAGE {
            format!("本页存档   {} 个", self.archive.list_used)
        } else {
            let used = self
                .archive
                .slots
                .iter()
                .filter(|s| !matches!(s, Slot::Empty))
                .count();
            format!("本页存档   {used} / {SLOTS_PER_PAGE}")
        };
        f.text(
            "archive_count",
            count,
            [design::MARGIN, NAV_Y + 14., 240., 26.],
            15.,
            design::MUTED,
        );
        if !branch {
        for (index, previous) in [(0usize, true), (1usize, false)] {
            let rect = page_arrow(previous);
            let available = if previous {
                self.archive.page > 0
            } else {
                self.archive.page + 1 < PAGES
            };
            design::focus_wash(f, rect, self.archive.arrow_hover[index], 1.);
            f.styled_text(
                if previous {
                    "archive_page_prev"
                } else {
                    "archive_page_next"
                },
                if previous { "‹" } else { "›" },
                [rect[0], rect[1] + 6., rect[2], 36.],
                28.,
                if available {
                    design::INK
                } else {
                    design::ink_alpha(design::MUTED, 0.45)
                },
                TextStyle {
                    centered: true,
                    ..Default::default()
                },
            );
            if available {
                self.buttons.push(Button {
                    rect,
                    action: Action::ArchivePage(if previous {
                        self.archive.page - 1
                    } else {
                        self.archive.page + 1
                    }),
                });
            }
        }
        for page in 0..PAGES {
            let rect = page_button(page);
            let selected = page == self.archive.page;
            let hover = self.archive.page_hover[page];
            let colour = design::mix(
                [design::MUTED[0], design::MUTED[1], design::MUTED[2]],
                design::ACCENT,
                hover,
            );
            f.styled_text(
                format!("archive_page_{page}"),
                (page + 1).to_string(),
                [rect[0], rect[1] + 8. - 2. * hover, rect[2], 28.],
                17.,
                if selected {
                    design::INK
                } else {
                    ink(colour, 1.)
                },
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
            f.text.last_mut().unwrap().set_fixed_font(design::ROMAN);
            if !selected {
                self.buttons.push(Button {
                    rect,
                    action: Action::ArchivePage(page),
                });
            }
        }
        // The accent dot travels under the numbers with the page marker.
        let dot_center = page_button(0)[0] + (self.archive.marker.value + 0.5) * PAGE_W;
        design::rounded(
            f,
            [dot_center - 3.5, NAV_Y + 40., 7., 7.],
            design::tint(design::ACCENT, 1.),
            3.5,
            0.,
        );
        }

        let quick = quick_load_control();
        let quick_entry = if saving {
            Some(("quick_save", "快速保存", Action::Save(0)))
        } else if self.archive.quick {
            Some(("quick_load", "读取快速存档", Action::PickArchive(0)))
        } else {
            None
        };
        if let Some((id, label, action)) = quick_entry {
            let drawn_at = (f.quads.len(), f.text.len());
            design::rounded(
                f,
                quick,
                design::tint(design::mix(design::PAPER, [255, 255, 255], 0.55), 1.),
                design::RADIUS,
                0.,
            );
            design::rounded(
                f,
                quick,
                design::tint(design::RULE, 1.),
                design::RADIUS,
                1.,
            );
            design::focus_wash(f, quick, self.archive.quick_focus, 1.);
            f.styled_text(
                id,
                label,
                [quick[0], quick[1] + 11., quick[2], 28.],
                17.,
                design::INK,
                TextStyle {
                    centered: true,
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            let scale = self.touch_press_scale(&action, quick[2]);
            self.buttons.push(Button {
                rect: quick,
                action,
            });
            super::touch::shrink_drawn(
                f,
                drawn_at,
                [quick[0] + quick[2] * 0.5, quick[1] + quick[3] * 0.5],
                scale,
            );
        }

        if let Some(slot) = self.archive.confirm {
            f.begin_overlay();
            f.rect(SCREEN, [0.02, 0.05, 0.08, 0.45]);
            let panel = [390., 250., 500., 220.];
            design::paper(f, panel, 1.);
            design::heading(
                f,
                "archive_overwrite",
                &format!("覆盖存档 {slot:02}？"),
                [410., 280., 460., 48.],
                28.,
                1.,
            );
            f.text.last_mut().unwrap().style.centered = true;
            f.styled_text(
                "archive_overwrite_note",
                "这个槽里已经有故事。",
                [410., 332., 460., 32.],
                16.,
                design::MUTED,
                TextStyle {
                    centered: true,
                    ..Default::default()
                },
            );
            // Same order as the shared dialog: cancel on the left, the destructive
            // action on the right. Overwrite keeps the sakura accent of its own so
            // it is not the quiet primary people can press without reading.
            self.buttons.clear();
            for (id, label, rect, action, selected, destructive) in [
                (
                    "archive_overwrite_no",
                    "取消",
                    [430., 390., 180., 52.],
                    Action::Back,
                    !self.archive.confirm_accept,
                    false,
                ),
                (
                    "archive_overwrite_yes",
                    "覆盖",
                    [670., 390., 180., 52.],
                    Action::ConfirmArchiveSave,
                    self.archive.confirm_accept,
                    true,
                ),
            ] {
                let drawn_at = (f.quads.len(), f.text.len());
                if destructive && selected {
                    design::rounded(
                        f,
                        rect,
                        design::tint(design::ACCENT, 1.),
                        12.,
                        0.,
                    );
                } else {
                    design::well(f, rect, 1.);
                }
                design::rounded(
                    f,
                    rect,
                    design::tint(
                        if destructive {
                            design::ACCENT
                        } else if selected {
                            design::PINE
                        } else {
                            design::RULE
                        },
                        1.,
                    ),
                    12.,
                    if selected { 2. } else { 1. },
                );
                f.styled_text(
                    id,
                    label,
                    // Text rect spans most of the 52px button so the label's
                    // own bounds meet the 44px touch-target floor.
                    [rect[0], rect[1] + 4., rect[2], 44.],
                    19.,
                    if destructive && selected {
                        [255, 248, 244, 255]
                    } else if destructive {
                        ink(design::ACCENT, 1.)
                    } else {
                        design::INK
                    },
                    TextStyle {
                        centered: true,
                        weight: Weight::SEMIBOLD,
                        ..Default::default()
                    },
                );
                let scale = self.touch_press_scale(&action, rect[2]);
                self.buttons.push(Button {
                    rect,
                    action,
                });
                super::touch::shrink_drawn(
                    f,
                    drawn_at,
                    [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                    scale,
                );
            }
        }
        if self.archive.confirming() && self.archive.confirm.is_none() {
            self.draw_archive_prompt(f);
        }
        if timing_frame {
            self.trace(format!("build_ui {:.1} ms", ms_since(draw_started)));
            if let Some(origin) = self.archive.trace_origin {
                self.trace(format!(
                    "first_frame {:.1} ms after open started",
                    ms_since(origin)
                ));
            }
            self.trace(format!(
                "log {}",
                save_open_log_path(&self.save_dir).display()
            ));
            self.flush_archive_trace();
        }
    }

    /// Slot zoom, drawn after the menu layer so the page title, side labels and page
    /// numbers stay around the picture and never cover it. The dialogue is already
    /// inside the picture. When the rect fills the screen the zoom ends and the live
    /// scene is what the next frame draws — no dim, rim, or fade after it.
    pub(super) fn draw_archive_zoom(&mut self, f: &mut Frame) {
        let Some(zoom) = self.archive.zoom.as_ref() else {
            return;
        };
        let from = zoom.from;
        let elapsed = zoom.elapsed;
        let amount = match zoom.phase {
            ZoomPhase::Out => super::motion::ease_in_out(elapsed / zoom_out_ms()),
            ZoomPhase::Back => 1. - super::motion::ease_in_out(elapsed / zoom_back_ms()),
        };
        let rect = lerp_rect(from, SCREEN, amount);
        self.buttons.clear();
        f.begin_overlay();
        f.rect(rect, [0.0, 0.0, 0.0, 1.]);
        let picture = self.archive.zoom.as_ref().unwrap().picture.clone();
        let lines = self.archive.zoom.as_ref().unwrap().lines.clone();
        let picture_at = f.quads.len();
        place_picture(f, &picture, rect);
        // The quick-load control is rounded. The corner eases out as the 16:9
        // picture fills the screen. The shader rounds the quad in place.
        let radius = 12. * (1. - amount);
        if radius > 0.4 {
            for quad in &mut f.quads[picture_at - 1..] {
                if quad.rect[2] > rect[2] * 0.85 && quad.rect[3] > rect[3] * 0.85 {
                    quad.rounding[0] = radius.max(quad.rounding[0]);
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_load_zoom_starts_on_the_control_and_stays_16_by_9() {
        let screen = 1280. / 720.;
        {
            let button = quick_load_control();
            let origin = quick_zoom_origin();
            assert!(
                (origin[2] / origin[3] - screen).abs() < 0.001,
                "origin {origin:?} is not 16:9"
            );
            // The picture covers the control, sharing its width, rather than floating above it.
            assert!((origin[0] - button[0]).abs() < 0.01);
            assert!((origin[2] - button[2]).abs() < 0.01);
            assert!(origin[1] <= button[1] + 0.01);
            assert!(origin[1] + origin[3] >= button[1] + button[3] - 0.01);
            assert!(origin[1] >= -0.01 && origin[1] + origin[3] <= 720.01);
            let mid = lerp_rect(origin, SCREEN, 0.35);
            assert!(
                (mid[2] / mid[3] - screen).abs() < 0.001,
                "mid-frame {mid:?} left 16:9"
            );
        }
        // The control is [976, 640, 240, 48]. A 240-wide 16:9 frame is 135 tall;
        // centred on the control it would leave the canvas, so it clamps to
        // y = 720 - 135 = 585, bottom flush with the canvas.
        assert_eq!(quick_zoom_origin(), [976., 585., 240., 135.]);
    }

    #[test]
    fn saved_at_is_read_from_the_tail_without_the_history() {
        let raw = b"{\"history\":[\"saved_at is not this\"],\"saved_at\": 1710001234}\n";
        assert_eq!(saved_at_in(raw), Some(1_710_001_234));
        assert_eq!(saved_at_in(br#"{"saved_at": null}"#), None);
        let directory = std::env::temp_dir().join(format!(
            "clannad-stamp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("slot-1.json");
        let mut body = vec![b' '; 80_000];
        body.extend_from_slice(br#"{"node_id":"x","saved_at":42}"#);
        std::fs::write(&path, &body).unwrap();
        assert_eq!(read_saved_at(&path), Some(42));
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn opening_the_load_page_records_each_stage() {
        let (mut ui, path) = super::super::tests::temporary_ui("save-open-log");
        ui.perform(Action::Open(View::Load));
        let _ = ui.frame();
        let mut found = None;
        for entry in std::fs::read_dir(&path).unwrap().flatten() {
            let log = entry.path().join("save-open.txt");
            if log.is_file() {
                found = std::fs::read_to_string(log).ok();
            }
        }
        let log = found.expect("save-open.txt");
        for stage in [
            "directory_listing",
            "rank_newest",
            "build_visible_page",
            "build_ui",
            "first_frame",
        ] {
            assert!(log.contains(stage), "{stage} missing from {log}");
        }
        std::fs::remove_dir_all(path).ok();
    }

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
        assert_eq!(label(&frame, "quick_load"), "读取快速存档");
        assert_eq!(label(&frame, "archive_hint"), "单击选中，双击读取。");
        ui.pointer_moved((30., 40.));
        ui.perform(Action::PickArchive(6));
        ui.pointer_moved((240., 180.));
        ui.perform(Action::PickArchive(6));
        assert_eq!(ui.view, View::Load);
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        // A nearby second click asks first on the windowed page.
        ui.perform(Action::PickArchive(6));
        assert!(ui.archive.confirming());
        ui.perform(Action::ArchiveDecide(true));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");

        ui.pointer_moved((30., 40.));
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::PickArchive(0));
        assert!(ui.archive.confirming());
        ui.perform(Action::ArchiveDecide(true));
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
        assert!(ui.archive.confirming());
        assert_eq!(ui.view, View::Save);
        ui.perform(Action::ArchiveDecide(true));
        assert_eq!(ui.archive.confirm, None);
        assert_eq!(ui.archive.page, 1);
        ui.perform(Action::Open(View::Load));
        assert_eq!(ui.archive.page, 1);
        fs::remove_file(ui.slot(3)).unwrap();
        ui.perform(Action::Open(View::Save));
        assert_eq!(ui.archive.page, 0);
        for slot in 1..=80 {
            if !ui.slot(slot).exists() {
                fs::write(ui.slot(slot), "occupied").unwrap();
            }
        }
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::Open(View::Save));
        assert_eq!(ui.archive.page, LIST_PAGE);
        assert_eq!(ui.archive.visible_slots().last(), Some(&81));
        assert!(matches!(ui.archive.slots.last(), Some(Slot::Empty)));
        ui.perform(Action::Save(81));
        assert!(ui.slot(81).is_file());
        assert_eq!(ui.archive.selection, Some(81));
        ui.key_pressed(&Key::Named(NamedKey::ArrowDown));
        assert_eq!(ui.archive.selection, Some(82));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(ui.slot(82).is_file());
        assert_eq!(ui.archive.list.last(), Some(&83));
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
        let frame = ui.frame();
        let cancel = frame
            .text
            .iter()
            .find(|text| text.id == "archive_overwrite_no")
            .unwrap();
        let overwrite = frame
            .text
            .iter()
            .find(|text| text.id == "archive_overwrite_yes")
            .unwrap();
        assert!(
            cancel.rect[0] < overwrite.rect[0],
            "cancel stays on the left of overwrite"
        );
        assert!(cancel.rect[3] >= 44. && overwrite.rect[3] >= 44.);
        // Left stays on cancel. Right moves to the destructive overwrite.
        ui.key_pressed(&Key::Named(NamedKey::ArrowLeft));
        assert!(!ui.archive.confirm_accept);
        ui.key_pressed(&Key::Named(NamedKey::ArrowRight));
        assert!(ui.archive.confirm_accept);
        ui.key_pressed(&Key::Named(NamedKey::ArrowLeft));
        assert!(!ui.archive.confirm_accept);
        assert_eq!(ui.archive.selection, Some(3));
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
        ui.pointer_moved((760., 416.));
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
    fn last_tab_scrolls_without_new_tabs_or_stale_clicks_and_loads_sparse_ids() {
        use clannad_remake::gamepad::{Direction, Event};
        use std::fs;
        use winit::event::MouseButton;
        let (mut ui, path) = super::super::tests::temporary_ui("archive-long-list");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.save(73);
        for id in 74..=120 {
            fs::copy(ui.slot(73), ui.slot(id)).unwrap();
        }
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.save(10000);
        // A newer unreadable slot must not hide the most recent readable one.
        for (slot, seconds) in [(10000, 5), (10001, 10)] {
            if slot == 10001 {
                fs::write(ui.slot(slot), "corrupt").unwrap();
            }
            fs::File::open(ui.slot(slot))
                .unwrap()
                .set_modified(std::time::SystemTime::now() + Duration::from_secs(seconds))
                .unwrap();
        }
        ui.perform(Action::Open(View::Load));
        assert_eq!(ui.archive.page, LIST_PAGE);
        assert_eq!(ui.archive.list.len(), 50);
        assert_eq!(ui.archive.scroll, 42);
        let f = ui.frame();
        assert_eq!(
            f.text
                .iter()
                .filter(|t| {
                    t.id.starts_with("archive_page_")
                        && t.id[13..].bytes().all(|b| b.is_ascii_digit())
                })
                .count(),
            PAGES
        );
        assert_eq!(
            f.text
                .iter()
                .filter(|t| t.id.ends_with("_number") && t.id.starts_with("slot_"))
                .count(),
            SLOTS_PER_PAGE
        );
        assert!(
            f.text
                .iter()
                .any(|t| t.id == "slot_10000_name" && t.value == "夜晚的小镇")
        );
        assert!(
            f.text
                .iter()
                .any(|t| t.id == "archive_count" && t.value == "本页存档   50 个")
        );
        assert!(
            !ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::PickArchive(10001)))
        );
        ui.perform(Action::PickArchive(10000));
        ui.wheel(1.);
        assert_eq!(ui.archive.scroll, 41);
        assert_eq!(ui.archive.selection, None);
        assert!(ui.buttons.is_empty());
        ui.perform(Action::PickArchive(10000));
        assert_eq!(ui.view, View::Load);
        ui.key_pressed(&Key::Named(NamedKey::Home));
        assert_eq!(ui.archive.visible_slots(), [73, 74, 75, 76, 77, 78, 79, 80]);
        ui.perform(Action::PickArchive(80));
        ui.gamepad(Event::Navigate(Direction::Down));
        assert_eq!(ui.archive.selection, Some(81));
        assert_eq!(ui.archive.scroll, 1);
        ui.gamepad(Event::Scroll(0., -1.));
        assert_eq!(ui.archive.scroll, 2);
        ui.key_pressed(&Key::Named(NamedKey::PageDown));
        assert_eq!(ui.archive.scroll, 10);
        ui.key_pressed(&Key::Named(NamedKey::PageUp));
        assert_eq!(ui.archive.scroll, 2);
        ui.key_pressed(&Key::Named(NamedKey::Home));
        ui.key_pressed(&Key::Named(NamedKey::PageUp));
        assert_eq!(ui.archive.page, LIST_PAGE - 1);
        ui.key_pressed(&Key::Named(NamedKey::PageDown));
        assert_eq!(ui.archive.page, LIST_PAGE);
        ui.frame();
        ui.pointer_moved((LIST_TRACK[0] + 10., LIST_TRACK[1] + 10.));
        ui.mouse_pressed(MouseButton::Left);
        ui.pointer_moved((LIST_TRACK[0] + 10., LIST_TRACK[1] + LIST_TRACK[3] - 10.));
        assert_eq!(ui.archive.scroll, ui.archive.max_scroll());
        ui.frame();
        ui.pointer_moved((400., 550.));
        ui.mouse_released(MouseButton::Left, &[]);
        assert_eq!(ui.archive.selection, None);
        ui.key_pressed(&Key::Named(NamedKey::End));
        ui.key_pressed(&Key::Named(NamedKey::ArrowUp));
        assert_eq!(ui.archive.selection, Some(10000));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert!(ui.archive.confirming());
        ui.perform(Action::ArchiveDecide(true));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        ui.perform(Action::Open(View::Load));
        ui.scroll_archive_to(0);
        ui.wheel(-1.);
        ui.frame();
        let [x, y, _, _] = card_rect(7);
        ui.pointer_moved((x + 300., y + 56.));
        for _ in 0..2 {
            ui.mouse_pressed(MouseButton::Left);
            ui.mouse_released(MouseButton::Left, &[]);
        }
        assert!(ui.archive.confirming());
        ui.perform(Action::ArchiveDecide(true));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn timeline_discovers_high_slots_without_opening_the_archive() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-timeline");
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.review_mode = false;
        ui.save(120);
        drop(ui);
        let mut ui = Ui::new(path.clone()).unwrap();
        assert!(ui.timeline.journal.visits.is_empty());
        ui.perform(Action::Open(View::Timeline));
        assert!(
            ui.timeline
                .journal
                .visits
                .iter()
                .any(|v| v.message == "chapter1.01100")
        );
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
                .filter(|b| matches!(b.action, Action::Save(1..)))
                .count(),
            SLOTS_PER_PAGE,
            "eight numbered slots; quick save is slot 0, checked below"
        );
        assert!(
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::Save(0)))
        );
        ui.perform(Action::Save(8));
        ui.perform(Action::Open(View::Load));
        let f = ui.frame();
        assert_eq!(
            f.text.iter().find(|t| t.id == "archive_count").unwrap().value,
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
        assert!(ui.archive.confirming());
        ui.perform(Action::ArchiveDecide(true));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::PickArchive(8));
        ui.perform(Action::PickArchive(8));
        ui.perform(Action::ArchiveDecide(true));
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
        let (quads, text) = growing
            .overlay_start
            .expect("zoom picture is its own overlay");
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
        assert!(
            growing.quads[quads..]
                .iter()
                .all(|quad| quad.rect != SCREEN),
            "the load page stays around the picture; it is not dimmed or flashed"
        );
        ui.tick_archive(zoom_out_ms() as u64);
        assert_eq!(ui.view, View::Play);
        assert!(
            !ui.archive_zooming(),
            "filling the screen enters the game; no cover stays up"
        );
        assert_eq!(ui.director.state.window.opacity(ui.director.now_ms), 1.);
        let arrived = ui.frame();
        assert!(
            arrived
                .text
                .iter()
                .any(|item| item.id == "dialogue" && item.color[3] == 255),
            "the game dialogue is already up when the picture fills the screen"
        );
        assert!(
            arrived.overlay_start.is_none(),
            "nothing fades over the live scene"
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn load_zoom_is_300ms_and_does_not_stick_after_the_game_appears() {
        assert_eq!(zoom_out_ms(), 300.);
        let (mut ui, path) = super::super::tests::temporary_ui("archive-zoom-clock");
        ui.archive.fullscreen = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.save(3);
        ui.perform(Action::Open(View::Load));
        ui.menu.tick(1000, true);
        ui.perform(Action::PickArchive(3));
        ui.perform(Action::PickArchive(3));
        assert_eq!(ui.view, View::Load);
        assert!(ui.archive.zoom.is_some());
        std::thread::sleep(std::time::Duration::from_millis(zoom_out_ms() as u64 + 40));
        ui.update();
        assert_eq!(ui.view, View::Play);
        assert!(
            !ui.archive_zooming(),
            "the cover must not stay after the game is showing"
        );
        ui.update();
        assert!(!ui.archive_zooming());
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn cards_are_two_columns_of_wide_rows_above_the_page_navigation() {
        // 2 columns x 4 rows, resting hit rects inside the paper margins.
        assert_eq!(card_rect(0), [64., 140., 564., 112.]);
        assert_eq!(card_rect(1), [652., 140., 564., 112.]);
        assert_eq!(card_rect(2), [64., 264., 564., 112.]);
        assert_eq!(card_rect(7), [652., 512., 564., 112.]);
        for index in 0..SLOTS_PER_PAGE {
            let card = card_rect(index);
            assert!(card[0] >= design::MARGIN && card[0] + card[2] <= 1280. - design::MARGIN);
            assert!(card[1] + card[3] <= NAV_Y, "card {index} reaches the navigation");
            // Thumbnail keeps the exact 16:9 the zoom lerps from.
            let album = Archive::default();
            let picture = album.picture_rect(index);
            assert!((picture[2] / picture[3] - 1280. / 720.).abs() < 0.001);
            assert!(picture[0] > card[0] && picture[1] > card[1]);
            assert!(picture[0] + picture[2] < card[0] + TEXT_DX);
        }
        // Bottom navigation: arrows flank ten page numbers, clear of the cards
        // and of the quick control, with Switch-sized touch height.
        assert!(page_arrow(true)[0] + page_arrow(true)[2] <= page_button(0)[0]);
        assert!(page_button(9)[0] + page_button(9)[2] <= page_arrow(false)[0]);
        assert!(page_arrow(false)[0] + page_arrow(false)[2] <= quick_load_control()[0]);
        for page in 0..PAGES {
            assert_eq!(page_button(page)[3], NAV_H);
            assert!(page_button(page)[1] >= NAV_Y);
        }
    }

    #[test]
    fn entry_stagger_and_focus_blend_advance_on_the_shared_clocks() {
        let mut album = Archive::default();
        album.restart_entry(true);
        album.selection = Some(1);
        assert_eq!(motion::stagger(album.enter_elapsed, 0), 0.);
        album.tick_pages(90, None, true, true);
        let first = motion::stagger(album.enter_elapsed, 0);
        let last = motion::stagger(album.enter_elapsed, 7);
        assert!(first > 0. && first < 1., "first card mid-rise: {first}");
        assert!(last < first, "later cards trail: {last} !< {first}");
        assert!(
            album.focus[0] > 0. && album.focus[0] < 1.,
            "focus wash eases in: {}",
            album.focus[0]
        );
        assert_eq!(album.focus[1], 0.);
        // Motion off settles everything at once.
        album.tick_pages(16, None, false, true);
        assert_eq!(motion::stagger(album.enter_elapsed, 7), 1.);
        assert_eq!(album.focus[0], 1.);
    }

    #[test]
    fn arrow_keys_walk_the_two_column_grid() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-grid-keys");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Save));
        ui.key_pressed(&Key::Named(NamedKey::ArrowDown));
        assert_eq!(ui.archive.selection, Some(1));
        ui.key_pressed(&Key::Named(NamedKey::ArrowDown));
        assert_eq!(ui.archive.selection, Some(3), "down moves one row of two");
        ui.key_pressed(&Key::Named(NamedKey::ArrowRight));
        assert_eq!(ui.archive.selection, Some(4));
        ui.key_pressed(&Key::Named(NamedKey::ArrowDown));
        assert_eq!(ui.archive.selection, Some(6));
        ui.key_pressed(&Key::Named(NamedKey::ArrowLeft));
        assert_eq!(ui.archive.selection, Some(5));
        ui.key_pressed(&Key::Named(NamedKey::ArrowUp));
        assert_eq!(ui.archive.selection, Some(3));
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn quick_load_from_pause_grows_over_the_load_page() {
        let (mut ui, path) = super::super::tests::temporary_ui("archive-quick-zoom");
        ui.archive.fullscreen = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.save(0);
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.perform(Action::Open(View::Pause));
        ui.perform(Action::Load(0));
        assert_eq!(ui.view, View::Load);
        assert!(ui.archive.zoom.is_some(), "quick load uses the slot zoom");
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        let growing = ui.frame();
        let (_, text) = growing
            .overlay_start
            .expect("the picture is an overlay on the load page");
        let heading = growing
            .text
            .iter()
            .position(|item| item.id == "panel_heading")
            .expect("load page title");
        assert!(heading < text);
        assert!(
            growing
                .text
                .iter()
                .any(|item| item.id.starts_with("archive_page_")),
            "page numbers stay on the page"
        );
        let overlay_quads = growing.overlay_start.unwrap().0;
        assert!(
            growing.quads[overlay_quads..]
                .iter()
                .all(|quad| quad.rect != SCREEN),
            "the page around the picture is not covered"
        );
        ui.tick_archive(zoom_out_ms() as u64 + 1);
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        assert!(!ui.archive_zooming());
        std::fs::remove_dir_all(path).ok();
    }
}

#[cfg(test)]
mod separation_tests {
    use super::super::tests::temporary_ui;
    use super::*;
    use clannad_remake::direction::Gate;
    use std::fs;

    fn choose_at_school(ui: &mut Ui) {
        ui.perform(Action::Jump("chapter1.02520".into()));
        ui.review_mode = false;
        ui.perform(Action::Advance);
        assert_eq!(ui.director.gate, Gate::Choice);
    }

    #[test]
    fn quick_resume_and_manual_are_independent_after_restart() {
        let (mut ui, root) = temporary_ui("separate-progress");
        ui.settings.no_window_animation = true;
        fs::create_dir_all(&ui.save_dir).unwrap();
        let retired = ui.save_dir.join("slot-0.json");
        persistence::write_snapshot(&retired, &ui.engine.snapshot()).unwrap();
        let original = fs::read(&retired).unwrap();
        assert!(!ui.slot(0).exists() && !ui.resume_path().exists());
        ui.perform(Action::Jump("hill.question".into()));
        ui.review_mode = false;
        ui.perform(Action::Save(0));
        ui.save(91);
        let quick = fs::read(ui.save_dir.join("quick.json")).unwrap();
        let manual = fs::read(ui.slot(91)).unwrap();
        assert!(!ui.resume_path().exists());
        ui.perform(Action::Jump("chapter1.01100".into()));
        ui.review_mode = false;
        ui.perform(Action::Open(View::Title));
        let normal = fs::read(ui.save_dir.join("resume.json")).unwrap();
        assert_ne!(normal, quick);
        ui.perform(Action::Jump("chapter1.02520".into()));
        ui.perform(Action::Advance);
        ui.perform(Action::Choice(0));
        ui.autosave();
        assert!(ui.branch_paths().unwrap().is_empty());
        assert_eq!(fs::read(ui.resume_path()).unwrap(), normal);
        drop(ui);
        let mut ui = Ui::new(root.clone()).unwrap();
        ui.perform(Action::Continue);
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        ui.perform(Action::Load(0));
        assert_eq!(ui.engine.node().id, "hill.question");
        ui.perform(Action::Open(View::Load));
        ui.frame();
        assert!(
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::Continue))
        );
        ui.perform(Action::Continue);
        assert!(ui.archive.confirming());
        let frame = ui.frame();
        assert!(
            frame
                .text
                .iter()
                .any(|t| t.id == "confirm_archive_label" && t.value == "继续上次")
        );
        ui.perform(Action::ArchiveDecide(true));
        assert_eq!(ui.engine.node().id, "chapter1.01100");
        assert_eq!(fs::read(ui.slot(0)).unwrap(), quick);
        assert_eq!(fs::read(ui.slot(91)).unwrap(), manual);
        assert_eq!(fs::read(retired).unwrap(), original);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn branch_list_reopens_actual_choice_and_keeps_manual_scroll() {
        let (mut ui, root) = temporary_ui("branch-list");
        ui.settings.no_window_animation = true;
        choose_at_school(&mut ui);
        let before = ui.director.snapshot();
        ui.perform(Action::Choice(99));
        assert!(ui.branch_paths().unwrap().is_empty());
        ui.perform(Action::Choice(0));
        let first = ui.engine.node().id.clone();
        let path = ui.branch_paths().unwrap().pop().unwrap();
        assert_eq!(
            persistence::read_snapshot(&path).unwrap().direction,
            Some(before.clone())
        );
        for index in 73..=90 {
            ui.save(index);
        }
        assert!(ui.branch_paths().unwrap().len() == 1);
        drop(ui);
        let mut ui = Ui::new(root.clone()).unwrap();
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Load));
        ui.scroll_archive_to(3);
        let rows = ui.archive.visible_slots();
        ui.key_pressed(&Key::Named(NamedKey::Tab));
        let frame = ui.frame();
        assert!(ui.archive.branches.is_some());
        assert!(!frame.text.iter().any(|t| t.id.starts_with("archive_page_")));
        assert!(
            frame
                .text
                .iter()
                .any(|t| t.id == "slot_1_body" && t.value.contains('／'))
        );
        assert_eq!(
            ui.buttons
                .iter()
                .filter(|b| matches!(b.action, Action::PickArchive(_)))
                .count(),
            1
        );
        ui.perform(Action::ArchiveMode(false));
        assert_eq!(rows, ui.archive.visible_slots());
        ui.perform(Action::ArchiveMode(true));
        ui.perform(Action::PickArchive(1));
        ui.perform(Action::ArchiveRead);
        assert!(ui.archive.confirming());
        ui.perform(Action::Back);
        assert_eq!(ui.view, View::Load);
        assert!(!ui.archive.confirming());
        ui.perform(Action::ArchiveRead);
        ui.key_pressed(&Key::Named(NamedKey::ArrowRight));
        ui.key_pressed(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.view, View::Play);
        // Loading reinstalls the current profile's persistent flags.
        let mut expected = before;
        expected.state.flags.extend(ui.story_progress.start_flags());
        assert_eq!(ui.director.snapshot(), expected);
        ui.perform(Action::Choice(1));
        assert_ne!(ui.engine.node().id, first);
        assert_eq!(ui.branch_paths().unwrap(), vec![path]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rotate_only_after_success_and_ignore_unrelated_files() {
        let (mut ui, root) = temporary_ui("branch-rotation");
        ui.settings.no_window_animation = true;
        choose_at_school(&mut ui);
        for i in 0..10 {
            ui.save_branch(i, i as u64).unwrap();
        }
        let first = ui.branch_paths().unwrap();
        let dir = ui.save_dir.join("auto");
        fs::write(dir.join("keep.json"), "untouched").unwrap();
        let blocked = dir.join("auto-00000000000000000011-11-000000000000000b.tmp");
        fs::create_dir(&blocked).unwrap();
        assert!(ui.save_branch(11, 11).is_err());
        assert_eq!(first, ui.branch_paths().unwrap());
        fs::remove_dir(&blocked).unwrap();
        ui.save_branch(11, 11).unwrap();
        ui.save_branch(11, 11).unwrap();
        let last = ui.branch_paths().unwrap();
        assert_eq!(last.len(), 10);
        assert_eq!(&last[1..], &first[..9]);
        assert!(!first[9].exists());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 11);
        ui.perform(Action::Open(View::Load));
        ui.perform(Action::ArchiveMode(true));
        ui.key_pressed(&Key::Named(NamedKey::End));
        assert_eq!(ui.archive.scroll, 4);
        assert_eq!(ui.archive.visible_slots()[5], 10);
        ui.key_pressed(&Key::Named(NamedKey::ArrowUp));
        assert_eq!(ui.archive.selection, Some(10));
        ui.frame();
        ui.perform(Action::Back);
        ui.perform(Action::Open(View::Save));
        ui.perform(Action::ArchiveMode(true));
        assert!(ui.archive.branches.is_none());
        ui.key_pressed(&Key::Named(NamedKey::F5));
        assert!(ui.slot(0).is_file());
        ui.perform(Action::Save(1));
        let bytes = fs::read(ui.slot(1)).unwrap();
        ui.perform(Action::Save(1));
        assert!(ui.archive.confirming());
        ui.perform(Action::ArchiveDecide(false));
        assert_eq!(bytes, fs::read(ui.slot(1)).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
