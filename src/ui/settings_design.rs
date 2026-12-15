//! Settings page: "winter letter" paper, one composition for desktop and Switch.
//!
//! Layout: full-screen ivory paper, page header on top, a horizontal tab rail
//! under it, one wide content column and an operation-hint footer. The tab
//! bodies in `settings.rs` / `fonts.rs` still author in the old wide coordinate
//! space; `finish_settings_content` maps that slice (quads, text, buttons and
//! slider hits together) into the content column, so hit rects always match what
//! is drawn. Pointer hover is inverse-mapped while a tab body is drawing.
//! Everything is a flat quad or a text run: no glass, glow, blur or shadow stacks.
use super::BindingAction;
use super::design;
use super::motion;
use super::settings::{SETTINGS_TABS, SettingChange, settings_hit_rect};
use super::settings_input::{ResetScope, SLIDER_END_INSET, SliderHit, SliderTarget};
use super::{Action, Button, Frame, Rect, Ui, View, contains};
use crate::audio::{PreviewMix, VOICE_CHARACTERS};
use crate::bindings::{self, Shortcut};
use crate::render::{Quad, STAFF_ORNAMENTS_TEXTURE, TITLE_LIGHTS_TEXTURE, TITLE_WORDMARK_TEXTURE, Text, TextStyle};
use glyphon::Weight;
use std::cell::Cell;
use std::collections::HashMap;

/// Shared ink, re-exported for the pages that already read it from here.
pub(super) const INK: [u8; 4] = design::INK;
pub(super) const MUTED: [u8; 4] = design::MUTED;
pub(super) const ACCENT: [u8; 4] = [design::ACCENT[0], design::ACCENT[1], design::ACCENT[2], 255];
const INPUT_SELECTED: [u8; 3] = design::PINE;
/// The whole 1280x720 canvas: the settings paper fills the screen on both targets.
pub(super) const SETTINGS_FULL_SCREEN: Rect = [0., 0., 1280., 720.];

/// Horizontal tab rail under the header (L moves left, R moves right, as the
/// shoulders suggest) and the wide content column below it. The column is as
/// wide as the tab bodies' authored space, so the finish-step mapping is 1:1
/// in both axes — the old side rail squeezed content by 0.856 x 1.08 and
/// visibly flattened pictures.
pub(super) const NAV_X: f32 = design::MARGIN;
pub(super) const NAV_Y: f32 = 128.;
pub(super) const NAV_W: f32 = 1280. - design::MARGIN * 2.;
pub(super) const NAV_CELL: f32 = NAV_W / 6.;
pub(super) const CONTENT_X: f32 = 108.;
pub(super) const CONTENT_W: f32 = 1065.;
const CONTENT_TOP: f32 = 200.;
/// Tab bodies author against this origin; the finish step maps it to the column.
const OLD_X: f32 = 100.;
const OLD_Y: f32 = 232.;
pub(super) const CONTENT_SX: f32 = CONTENT_W / 1065.;
const CONTENT_SY: f32 = 1.;

pub(super) fn settings_nav_rect(tab: usize) -> Rect {
    let position = SETTINGS_TABS.iter().position(|&(id, _)| id == tab).unwrap_or(0);
    [NAV_X + position as f32 * NAV_CELL, NAV_Y, NAV_CELL, design::ROW_H]
}
pub(super) fn settings_nav_hit_rect(tab: usize) -> Rect {
    let [x, y, w, h] = settings_nav_rect(tab);
    [x - 4., y - 2., w + 8., h + 4.]
}
fn map_x(x: f32) -> f32 { CONTENT_X + (x - OLD_X) * CONTENT_SX }
fn map_y(y: f32) -> f32 { CONTENT_TOP + (y - OLD_Y) * CONTENT_SY }
fn map_rect([x, y, w, h]: Rect) -> Rect { [map_x(x), map_y(y), w * CONTENT_SX, h * CONTENT_SY] }
fn unmap_point((x, y): (f32, f32)) -> (f32, f32) {
    (OLD_X + (x - CONTENT_X) / CONTENT_SX, OLD_Y + (y - CONTENT_TOP) / CONTENT_SY)
}

/// Left disc on the staff ornament sheet (the dandelion sun). Already resident.
pub(super) fn dandelion_seal(f: &mut Frame, rect: Rect, alpha: f32) {
    ornament_disc(f, rect, 2., alpha);
}

/// Right disc: the thin gold ring. Its interior is transparent.
pub(super) fn ornament_ring(f: &mut Frame, rect: Rect, alpha: f32) {
    ornament_disc(f, rect, 518., alpha);
}

fn ornament_disc(f: &mut Frame, rect: Rect, atlas_x: f32, alpha: f32) {
    f.image(rect, STAFF_ORNAMENTS_TEXTURE, alpha);
    f.quads.last_mut().unwrap().uv = [atlas_x / 1032., 2. / 576., 500. / 1032., 500. / 576.];
}

/// The petal at the bottom of the ornament sheet.
pub(super) fn cherry_petal(f: &mut Frame, center: [f32; 2], width: f32, rotation: f32, alpha: f32) {
    let height = width * 60. / 96.;
    f.image(
        [
            center[0] - width * 0.5,
            center[1] - height * 0.5,
            width,
            height,
        ],
        STAFF_ORNAMENTS_TEXTURE,
        alpha,
    );
    let petal = f.quads.last_mut().unwrap();
    petal.uv = [2. / 1032., 515. / 576., 96. / 1032., 60. / 576.];
    petal.rotation = rotation;
    petal.pivot = center;
}

/// One cell of the title-screen light atlas, drawn additively. Already resident.
pub(super) fn title_light(f: &mut Frame, rect: Rect, cell: usize, alpha: f32) {
    f.image(rect, TITLE_LIGHTS_TEXTURE, alpha);
    let light = f.quads.last_mut().unwrap();
    light.uv = [
        (cell % 4) as f32 * 0.25,
        (cell / 4) as f32 * 0.25,
        0.25,
        0.25,
    ];
    light.additive = true;
}

pub(super) fn color(rgb: [u8; 3], alpha: f32) -> [f32; 4] {
    design::tint(rgb, alpha)
}
pub(super) fn control(selected: bool) -> [f32; 4] {
    if selected {
        design::tint(design::ACCENT, 0.16)
    } else {
        design::tint(design::PAPER_DEEP, 0.8)
    }
}
pub(super) fn line(f: &mut Frame, a: [f32; 2], b: [f32; 2], tint: [f32; 4]) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    f.rect([a[0], a[1], dx.hypot(dy), 1.4], tint);
    let q = f.quads.last_mut().unwrap();
    q.rotation = dy.atan2(dx);
    q.pivot = a;
}
fn rounded(f: &mut Frame, rect: Rect, tint: [f32; 4], radius: f32, border: f32) {
    f.rect(rect, tint);
    f.quads.last_mut().unwrap().rounding = [radius, border];
}
fn label(f: &mut Frame, id: &str, value: &str, rect: Rect, size: f32, bold: bool) {
    f.styled_text(
        id,
        value,
        rect,
        size,
        INK,
        TextStyle {
            weight: if bold {
                Weight::SEMIBOLD
            } else {
                Weight::NORMAL
            },
            ..Default::default()
        },
    );
}

pub(super) fn tab_icon(f: &mut Frame, index: usize, x: f32, y: f32, ink: [f32; 4]) {
    let paths: &[&[[f32; 2]]] = match index {
        0 => &[
            &[[0., 0.], [15., 0.], [15., 11.], [0., 11.], [0., 0.]],
            &[[7.5, 11.], [7.5, 15.]],
            &[[3., 15.], [12., 15.]],
        ],
        5 => &[
            &[[0., 1.], [11., 1.]],
            &[[5.5, 1.], [5.5, 15.]],
            &[[2., 15.], [9., 15.]],
            &[[11., 15.], [14., 7.], [17., 15.]],
            &[[12., 12.], [16., 12.]],
        ],
        1 => &[&[
            [8., 2.],
            [3., 0.],
            [0., 1.],
            [0., 14.],
            [3., 13.],
            [8., 15.],
            [13., 13.],
            [16., 14.],
            [16., 1.],
            [13., 0.],
            [8., 2.],
            [8., 15.],
        ]],
        2 => &[
            &[
                [0., 5.],
                [4., 5.],
                [9., 1.],
                [9., 15.],
                [4., 11.],
                [0., 11.],
                [0., 5.],
            ],
            &[[12., 4.], [14., 8.], [12., 12.]],
            &[[15., 1.], [18., 8.], [15., 15.]],
        ],
        3 => &[
            &[[5., 0.], [11., 0.], [11., 10.], [5., 10.], [5., 0.]],
            &[[2., 7.], [2., 11.], [8., 14.], [14., 11.], [14., 7.]],
            &[[8., 14.], [8., 17.]],
            &[[4., 17.], [12., 17.]],
        ],
        _ => &[
            &[[0., 4.], [16., 4.]],
            &[[0., 12.], [16., 12.]],
            &[[5., 1.], [5., 7.]],
            &[[11., 9.], [11., 15.]],
        ],
    };
    for path in paths {
        for pair in path.windows(2) {
            line(
                f,
                [x + pair[0][0], y + pair[0][1]],
                [x + pair[1][0], y + pair[1][1]],
                ink,
            );
        }
    }
}

fn luminance([r, g, b, _]: [f32; 4]) -> f32 {
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

const KEYBOARD_SCALE: f32 = 0.68;
fn keyboard_rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    [
        120. + x * KEYBOARD_SCALE,
        307. + y * KEYBOARD_SCALE,
        width * KEYBOARD_SCALE,
        height * KEYBOARD_SCALE,
    ]
}
const MOUSE_AREAS: [(Rect, &str); 5] = [
    ([710., 333., 34., 54.], "MouseLeft"),
    ([758., 333., 34., 54.], "MouseRight"),
    ([742., 342., 19., 17.], "MouseMiddle"),
    ([742., 327., 19., 15.], "WheelUp"),
    ([742., 359., 19., 14.], "WheelDown"),
];
pub(super) fn rounded_all_corners(
    f: &mut Frame,
    rect: Rect,
    tint: [f32; 4],
    radius: f32,
    border: f32,
) {
    rounded(f, rect, tint, radius, border);
    f.quads.last_mut().unwrap().shape = 4.;
}

/// Fill and the authored ink that stay readable together.
/// `rendered` is the color the label will actually be: the custom UI color when one
/// is set, otherwise the color this control authors. The renderer replaces UI text
/// with the custom color, so the fill has to contrast with that color, not with a
/// color we only hoped to draw.
pub(super) fn contrasting_selection(rendered: [u8; 3]) -> ([u8; 3], [u8; 4]) {
    const DARK: [u8; 3] = design::PINE;
    const CREAM: [u8; 3] = design::PAPER;
    let text = luminance(color(rendered, 1.));
    let dark = luminance(color(DARK, 1.));
    let cream = luminance(color(CREAM, 1.));
    let ratio = |a: f32, b: f32| {
        let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    };
    if ratio(text, dark) >= ratio(text, cream) {
        (DARK, [255, 255, 255, 255])
    } else {
        (CREAM, design::INK)
    }
}

/// Selected segment or chip: a flat pine (or paper, under a dark custom ink) fill
/// with a hairline rim. No lens, no glow.
pub(super) fn selected_chip(f: &mut Frame, rect: Rect, alpha: f32, rendered: [u8; 3]) {
    if alpha <= 0. || rect[2] < 2. || rect[3] < 2. {
        return;
    }
    let (fill, _) = contrasting_selection(rendered);
    let radius = (rect[3] * 0.5).min(design::RADIUS);
    rounded_all_corners(f, rect, color(fill, alpha), radius, 0.);
    let rim = if fill[0] > 180 { design::ACCENT } else { design::RULE };
    rounded_all_corners(f, rect, color(rim, alpha), radius, 1.);
}
fn mouse_curve(f: &mut Frame, points: [[f32; 2]; 4], tint: [f32; 4]) {
    let mut previous = points[0];
    for step in 1..=20 {
        let t = step as f32 / 20.;
        let u = 1. - t;
        let point = std::array::from_fn(|axis| {
            u.powi(3) * points[0][axis]
                + 3. * u * u * t * points[1][axis]
                + 3. * u * t * t * points[2][axis]
                + t.powi(3) * points[3][axis]
        });
        line(f, previous, point, tint);
        previous = point;
    }
}
fn mouse_reference_point([x, y]: [f32; 2]) -> [f32; 2] {
    [751. + (x - 205.) * 0.7, 316. + (y - 189.) * 0.7]
}
fn draw_mouse_guide(f: &mut Frame, selected: impl Fn(&str) -> bool) {
    let [x, y] = mouse_reference_point([131., 187.]);
    f.rect([x, y, 149. * 0.7, 218. * 0.7], color(INPUT_SELECTED, 1.));
    let shell = f.quads.last_mut().unwrap();
    shell.shape = if selected("MouseLeft") {
        6.
    } else if selected("MouseRight") {
        7.
    } else {
        5.
    };
    shell.rounding = [1.5, 0.];
    for points in [
        [[139., 234.], [143., 282.], [145., 344.], [157., 384.]],
        [[268., 234.], [270., 278.], [262., 347.], [254., 384.]],
    ] {
        mouse_curve(
            f,
            points.map(mouse_reference_point),
            color([38, 54, 58], 0.8),
        );
    }
    let [x, y] = mouse_reference_point([192., 205.]);
    rounded_all_corners(
        f,
        [x, y, 27. * 0.7, 64. * 0.7],
        color([38, 54, 58], 0.85),
        2.8,
        1.5,
    );
    let [x, y] = mouse_reference_point([199., 211.]);
    let wheel_selected = ["MouseMiddle", "WheelUp", "WheelDown"]
        .into_iter()
        .any(&selected);
    rounded_all_corners(
        f,
        [x, y, 12. * 0.7, 38. * 0.7],
        color(
            if wheel_selected {
                INPUT_SELECTED
            } else {
                [36, 75, 64]
            },
            if wheel_selected { 1. } else { 0.65 },
        ),
        3.,
        if wheel_selected { 0. } else { 1.2 },
    );
    for (part, y, dy) in [("WheelUp", 334., -4.), ("WheelDown", 365., 4.)] {
        let tint = color(INPUT_SELECTED, if selected(part) { 1. } else { 0.55 });
        line(f, [747., y], [751., y + dy], tint);
        line(f, [751., y + dy], [755., y], tint);
    }
}

#[derive(Clone, Default)]
struct Content {
    quads: Vec<Quad>,
    text: Vec<Text>,
}
impl Content {
    fn from_frame(f: &Frame, start: (usize, usize)) -> Self {
        Self {
            quads: f.quads[start.0..].to_vec(),
            text: f.text[start.1..].to_vec(),
        }
    }
    fn paint_one_quad(f: &mut Frame, original: &Quad, opacity: f32, dx: f32, dy: f32) {
        let mut q = original.clone();
        q.rect[0] += dx;
        q.pivot[0] += dx;
        q.rect[1] += dy;
        q.pivot[1] += dy;
        q.tint[3] *= opacity;
        q.bottom_tint[3] *= opacity;
        f.quads.push(q);
    }
    fn paint_one_text(f: &mut Frame, original: &Text, opacity: f32, dx: f32, dy: f32) {
        let mut t = original.clone();
        t.rect[0] += dx;
        t.rect[1] += dy;
        if let Some(clip) = &mut t.clip {
            clip[0] += dx;
            clip[1] += dy;
        }
        t.color[3] = (t.color[3] as f32 * opacity).round() as u8;
        if let Some((color, _)) = &mut t.style.shadow {
            color[3] = (color[3] as f32 * opacity) as u8;
        }
        if let Some((color, _)) = &mut t.style.outline {
            color[3] = (color[3] as f32 * opacity) as u8;
        }
        f.text.push(t);
    }
    fn paint(&self, f: &mut Frame, opacity: f32, dx: f32, dy: f32) {
        for q in &self.quads {
            Self::paint_one_quad(f, q, opacity, dx, dy);
        }
        for t in &self.text {
            Self::paint_one_text(f, t, opacity, dx, dy);
        }
    }
    /// Incoming rows rise and fade in stagger order (shared page motion): the row
    /// is read off the drawn y, so no per-row state is kept anywhere.
    /// Rows stagger in; with a tab direction they also slide in horizontally
    /// from the side the new tab sits on (`dx` is the full travel).
    fn paint_staggered(&self, f: &mut Frame, elapsed_ms: f32, dx: f32) {
        let row = |y: f32| (((y - CONTENT_TOP) / (design::ROW_H + design::ROW_GAP)).floor().max(0.) as usize).min(7);
        for q in &self.quads {
            let p = motion::stagger(elapsed_ms, row(q.rect[1]));
            Self::paint_one_quad(f, q, p, dx * (1. - p), motion::page::RISE_PX * (1. - p));
        }
        for t in &self.text {
            let p = motion::stagger(elapsed_ms, row(t.rect[1]));
            Self::paint_one_text(f, t, p, dx * (1. - p), motion::page::RISE_PX * (1. - p));
        }
    }
}

/// Tab-content crossfade on the shared page clock: the old page fades/rises out
/// over the first part of `content_ms`, the new page staggers in by row. Only
/// opacity and a small vertical displacement move.
pub(super) struct Motion {
    elapsed: u64,
    presented: Content,
    outgoing: Option<Content>,
    /// Tab travel direction: +1 the new tab is to the right, -1 to the left,
    /// 0 for a plain crossfade (character portrait).
    direction: f32,
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            elapsed: u64::MAX / 2,
            presented: Content::default(),
            outgoing: None,
            direction: 0.,
        }
    }
}
impl Motion {
    fn total_ms() -> f32 {
        motion::page::content_ms() + 5. * motion::page::STAGGER_MS
    }
    fn outgoing_ms() -> f32 {
        motion::page::content_ms() * 0.45
    }
    fn settled(&self) -> bool {
        self.elapsed as f32 >= Self::total_ms()
    }
    /// Input gate for the gamepad layer: Confirm/Navigate wait out the tab
    /// crossfade. Same instant as `settled` (400 ms on desktop, as before;
    /// the Switch stagger runs longer), so input never lands on a page whose
    /// buttons are still withheld by `finish_settings_content`.
    pub fn ready(&self) -> bool {
        self.settled()
    }
    pub fn begin(&mut self) {
        self.begin_toward(0.);
    }
    pub fn begin_toward(&mut self, direction: f32) {
        self.direction = direction;
        // A rapid second selection continues the current exit instead of flashing
        // the untouched old page back to full opacity. The newest tab wins.
        if self.elapsed as f32 >= Self::outgoing_ms() {
            self.outgoing = Some(self.presented.clone());
            self.elapsed = 0;
        }
    }
    fn tick(&mut self, delta: u64, animated: bool) {
        self.elapsed = if animated {
            (self.elapsed + delta).min(Self::total_ms() as u64)
        } else {
            Self::total_ms() as u64
        };
        if self.settled() {
            self.outgoing = None;
        }
    }
    fn exiting(&self) -> bool {
        (self.elapsed as f32) < Self::outgoing_ms() && self.outgoing.is_some()
    }
    fn paint_outgoing(&self, f: &mut Frame) -> bool {
        if !self.exiting() {
            return false;
        }
        let p = motion::ease_in_out(self.elapsed as f32 / Self::outgoing_ms());
        // The old page leaves toward the side opposite the new tab.
        self.outgoing
            .as_ref()
            .unwrap()
            .paint(f, 1. - p, -self.direction * 24. * p, -motion::page::RISE_PX * p);
        true
    }
    fn finish(&mut self, f: &mut Frame, start: (usize, usize)) {
        let raw = Content::from_frame(f, start);
        f.quads.truncate(start.0);
        f.text.truncate(start.1);
        let incoming = (self.elapsed as f32 - Self::outgoing_ms()).max(0.);
        raw.paint_staggered(f, incoming, self.direction * 24.);
        self.presented = Content::from_frame(f, start);
    }
    /// Same clock without the row stagger (the character portrait crossfade).
    fn finish_uniform(&mut self, f: &mut Frame, start: (usize, usize)) {
        let raw = Content::from_frame(f, start);
        f.quads.truncate(start.0);
        f.text.truncate(start.1);
        let incoming = (self.elapsed as f32 - Self::outgoing_ms()).max(0.);
        let p = motion::ease_in_out(incoming / motion::page::row_ms());
        raw.paint(f, p, 0., motion::page::RISE_PX * (1. - p));
        self.presented = Content::from_frame(f, start);
    }
}
#[derive(Default)]
pub(super) struct ValueMotion {
    pub value: f32,
    from: f32,
    target: f32,
    elapsed: u64,
    initialized: bool,
}
impl ValueMotion {
    fn duration() -> u64 { motion::page::content_ms() as u64 }
    pub(super) fn snap(&mut self, value: f32) {
        self.value = value;
        self.from = value;
        self.target = value;
        self.elapsed = Self::duration();
        self.initialized = true;
    }
    fn sync(&mut self, value: f32) {
        if !self.initialized || (self.target - value).abs() > 0.0001 {
            // Direct adjustment takes over immediately; only character selection
            // interpolates the presentation, never the persisted audio settings.
            self.snap(value);
        }
    }
    pub fn selection_sample(&mut self, index: usize, animated: bool) -> (f32, f32) {
        let next = index as f32;
        if !self.initialized || !animated {
            self.snap(next);
        } else if self.target != next {
            self.select(self.value, next);
        }
        let t = self.elapsed as f32 / Self::duration() as f32;
        (self.value, 4. * t * (1. - t))
    }
    pub fn select(&mut self, previous: f32, next: f32) {
        if !self.initialized {
            self.snap(previous);
        }
        self.from = self.value;
        self.target = next;
        self.elapsed = 0;
    }
    fn tick(&mut self, delta: u64, animated: bool) {
        self.tick_duration(delta, animated, Self::duration());
    }
    pub(super) fn tick_duration(&mut self, delta: u64, animated: bool, duration: u64) {
        if !self.initialized {
            return;
        }
        self.elapsed = if animated {
            self.elapsed.saturating_add(delta).min(duration)
        } else {
            duration
        };
        let t = self.elapsed as f32 / duration as f32;
        let amount = motion::ease_in_out(t);
        self.value = self.from + (self.target - self.from) * amount;
        if self.elapsed == duration {
            self.value = self.target;
        }
    }
}

/// The selected-tab wash travelling along the rail on the shared content clock.
struct TabMotion {
    selected: usize,
    from: f32,
    elapsed: u64,
}
impl TabMotion {
    fn center(&self) -> f32 {
        let target = settings_nav_rect(self.selected);
        let target = target[0] + target[2] * 0.5;
        let amount = motion::ease_in_out(self.elapsed as f32 / motion::page::content_ms());
        self.from + (target - self.from) * amount
    }
    fn select(&mut self, tab: usize) {
        if self.selected != tab {
            self.from = self.center();
            self.selected = tab;
            self.elapsed = 0;
        }
    }
    fn tick(&mut self, delta: u64, animated: bool) {
        let total = motion::page::content_ms() as u64;
        self.elapsed = if animated { (self.elapsed + delta).min(total) } else { total };
    }
}
impl Default for TabMotion {
    fn default() -> Self {
        let rect = settings_nav_rect(0);
        Self { selected: 0, from: rect[0] + rect[2] * 0.5, elapsed: u64::MAX / 2 }
    }
}

pub(super) struct State {
    pub page: Motion,
    pub voice: Motion,
    pub volume: ValueMotion,
    pub subtitle_selection: ValueMotion,
    pub font_selection: ValueMotion,
    pub font_picker: ValueMotion,
    pub display_mode_selection: ValueMotion,
    pub art_selection: ValueMotion,
    pub transition_selection: ValueMotion,
    pub reading_wait_selection: ValueMotion,
    pub character: usize,
    pub shortcut: usize,
    tabs: TabMotion,
    control_hover: Vec<(Rect, f32)>,
    /// True while a tab body draws in old coordinates (hover inverse-mapping).
    drawing_content: Cell<bool>,
    voice_scroll: f32,
    voice_scroll_target: f32,
    /// Presented switch-knob offset, then the offset it is sliding toward.
    knobs: HashMap<String, [f32; 2]>,
    /// Presented slider-thumb growth (0 at rest, 1 while dragging).
    thumbs: HashMap<String, [f32; 2]>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            page: Motion::default(),
            voice: Motion::default(),
            volume: ValueMotion::default(),
            subtitle_selection: ValueMotion::default(),
            font_selection: ValueMotion::default(),
            font_picker: ValueMotion::default(),
            display_mode_selection: ValueMotion::default(),
            art_selection: ValueMotion::default(),
            transition_selection: ValueMotion::default(),
            reading_wait_selection: ValueMotion::default(),
            character: 0,
            shortcut: 0,
            tabs: TabMotion::default(),
            control_hover: Vec::new(),
            drawing_content: Cell::new(false),
            voice_scroll: 0.,
            voice_scroll_target: 0.,
            knobs: HashMap::new(),
            thumbs: HashMap::new(),
        }
    }
}
impl State {
    pub fn select_tab(&mut self, tab: usize) {
        self.tabs.select(tab);
    }

    pub fn select_shortcut(&mut self, index: usize) {
        self.shortcut = index.min(Shortcut::ALL.len() + FIXED_GUIDE.len() - 1);
    }
    pub fn scroll_voices(&mut self, delta: f32) {
        let target = (self.voice_scroll_target + delta).clamp(0., 38.);
        if target != self.voice_scroll_target {
            self.voice_scroll_target = target;
            self.control_hover.clear();
        }
    }
    /// Follow the finger. The list is one row taller than the viewport, so 38 px shows everyone.
    pub fn drag_voices(&mut self, scroll: f32) {
        let scroll = scroll.clamp(0., 38.);
        self.voice_scroll = scroll;
        self.voice_scroll_target = scroll;
    }
    pub fn voice_scroll_value(&self) -> f32 {
        self.voice_scroll
    }

    /// Knob offset, sliding toward `target` (-8 or 8). The first frame snaps.
    pub(super) fn presented_knob(&mut self, id: &str, target: f32, animated: bool) -> f32 {
        let entry = self.knobs.entry(id.to_string()).or_insert([target, target]);
        entry[1] = target;
        if !animated {
            entry[0] = target;
        }
        entry[0]
    }

    /// 0 at rest, 1 while the thumb is dragged. Approaches across ticks.
    pub(super) fn presented_thumb(&mut self, id: &str, dragging: bool) -> f32 {
        let target = if dragging { 1. } else { 0. };
        let entry = self.thumbs.entry(id.to_string()).or_insert([target, target]);
        entry[1] = target;
        entry[0]
    }
    pub fn tick(&mut self, delta: u64, animated: bool) {
        self.voice_scroll += (self.voice_scroll_target - self.voice_scroll)
            * if animated {
                1. - (-(delta as f32) / 65.).exp()
            } else {
                1.
            };
        if (self.voice_scroll_target - self.voice_scroll).abs() < 0.05 {
            self.voice_scroll = self.voice_scroll_target;
        }
        self.page.tick(delta, animated);
        self.voice.tick(delta, animated);
        self.volume.tick(delta, animated);
        self.subtitle_selection.tick(delta, animated);
        self.font_selection.tick(delta, animated);
        self.font_picker.tick_duration(delta, animated, 280);
        self.display_mode_selection.tick(delta, animated);
        self.art_selection.tick(delta, animated);
        self.transition_selection.tick(delta, animated);
        self.reading_wait_selection.tick(delta, animated);
        self.tabs.tick(delta, animated);
        for presented in self.knobs.values_mut().chain(self.thumbs.values_mut()) {
            presented[0] = motion::focus_blend(presented[0], presented[1], delta as f32, animated);
        }
    }
}

impl Ui {
    fn settings_hover_ready(&self) -> bool {
        self.view == View::Settings && self.settings_design.page.settled()
    }

    fn settings_hover_pointer(&self) -> Option<(f32, f32)> {
        let point = (self.settings_hover_ready()
            && self.font_color_picker.is_none()
            && self.menu.pointer_ready()
            && self.panel.reset.is_none()
            && self.panel.dragging.is_none())
        .then(|| self.menu.local_point(false, self.cursor))?;
        // Tab bodies author in old coordinates; their hover rects live there too.
        Some(if self.settings_design.drawing_content.get() {
            unmap_point(point)
        } else {
            point
        })
    }

    /// Pointer in the coordinate space the current drawing code authors in:
    /// old tab-body coordinates inside the content column, page coordinates else.
    fn content_pointer(&self) -> (f32, f32) {
        let point = self.menu.local_point(false, self.cursor);
        if self.settings_design.drawing_content.get() {
            unmap_point(point)
        } else {
            point
        }
    }

    pub(super) fn tick_settings_hover(&mut self, delta: u64) {
        self.tick_settings_focus(delta);
        if self.settings.no_window_animation || !self.settings_hover_ready() {
            self.settings_design.control_hover.clear();
            return;
        }
        let pointer = self.settings_hover_pointer();
        self.settings_design.control_hover.retain_mut(|(rect, amount)| {
            let hovered = pointer.is_some_and(|point| contains(*rect, point));
            let target = if hovered { 1. } else { 0. };
            *amount = motion::focus_blend(*amount, target, delta as f32, true);
            hovered || *amount > 0.
        });
    }

    pub(super) fn settings_hover_amount(&mut self, rect: Rect) -> f32 {
        let hovered = self.settings_hover_pointer().is_some_and(|point| contains(rect, point));
        if self.settings.no_window_animation {
            return if hovered { 1. } else { 0. };
        }
        let controls = &mut self.settings_design.control_hover;
        if let Some((_, amount)) = controls.iter().find(|(candidate, _)| *candidate == rect) {
            return *amount;
        }
        if hovered {
            controls.push((rect, 0.));
        }
        0.
    }

    pub(super) fn settings_hover_style(&mut self, rect: Rect) -> ([u8; 4], f32, f32) {
        let amount = self.settings_hover_amount(rect);
        let mixed = design::mix([INK[0], INK[1], INK[2]], design::ACCENT, amount);
        let motion_amount = if self.settings.no_window_animation { 0. } else { amount };
        ([mixed[0], mixed[1], mixed[2], 255], 1. + 0.03 * motion_amount, motion_amount)
    }

    /// One opaque ivory paper filling the screen on both targets, with a hairline
    /// letter frame inset from the edge. No scene, scrim, shadow or particles.
    pub(super) fn settings_surface(&self, f: &mut Frame, _rect: Rect) {
        let [x, y, w, h] = SETTINGS_FULL_SCREEN;
        design::paper(f, [x - 16., y - 16., w + 32., h + 32.], 1.);
        design::rounded(f, [18., 18., 1244., 684.], design::tint(design::RULE, 0.9), design::RADIUS, 1.);
    }

    pub(super) fn settings_header(&mut self, f: &mut Frame) {
        let (title, caption) = if self.view == View::Fonts {
            ("文本与字体", "FONTS")
        } else {
            ("环境设置", "SETTINGS")
        };
        design::page_header(f, "panel", title, caption, 112., 36., 1104., 1.);
        // Keep the long-standing heading id other pages/tests look up.
        if let Some(text) = f.text.iter_mut().rev().find(|t| t.id == "panel_title") {
            text.id = "panel_heading".into();
        }
        f.image([1016., 44., 150., 35.], TITLE_WORDMARK_TEXTURE, 0.5);
        self.paint_switch_settings_marks(f);
        let tint = design::tint(design::PINE, 0.9);
        line(f, [92., 58.], [78., 72.], tint);
        line(f, [78., 72.], [92., 86.], tint);
        self.buttons.push(Button {
            rect: [design::MARGIN, 36., 40., 72.],
            action: Action::Back,
        });
    }

    /// Kept for the Switch preview entry: the same paper as everywhere else.
    #[allow(dead_code)] // entry kept for Switch preview/tests
    pub(super) fn paint_switch_settings_surface(&self, f: &mut Frame) {
        self.settings_surface(f, SETTINGS_FULL_SCREEN);
    }

    /// Small flat ornaments in the header margin (already-resident atlas cells).
    pub(super) fn paint_switch_settings_marks(&mut self, f: &mut Frame) {
        dandelion_seal(f, [968., 40., 40., 40.], 0.85);
        cherry_petal(f, [958., 92.], 16., 0.6, 0.7);
    }

    /// The settings sheet as one picture: paper, header, rail, footer, first tab.
    #[allow(dead_code)] // entry kept for Switch preview/tests
    pub(super) fn paint_switch_settings_preview(&mut self, f: &mut Frame) {
        self.paint_switch_settings_surface(f);
        self.settings_header(f);
        self.draw_settings_tabs(f);
        self.settings_footer(f);
        let start = self.settings_content_start(f);
        self.draw_display_settings(f);
        self.finish_settings_content(f, start);
    }

    /// Kept name for the Switch entry; there is only one tab rail now.
    #[allow(dead_code)] // entry kept for Switch preview/tests
    pub(super) fn draw_switch_tabs(&mut self, f: &mut Frame) {
        self.draw_settings_tabs(f);
    }

    /// Horizontal tab rail under the header: icon + label cells, the selected
    /// cell carries the accent wash (travelling sideways), then the content
    /// row rules. L / R move along the rail in the direction they point.
    pub(super) fn draw_settings_tabs(&mut self, f: &mut Frame) {
        if self.settings.no_window_animation {
            self.settings_design.tabs.tick(0, false);
        }
        // Rail well first: one flat inset behind the six cells.
        let rail = [NAV_X - 8., NAV_Y - 8., NAV_W + 16., design::ROW_H + 16.];
        design::well(f, rail, 1.);
        self.draw_content_row_rules(f);
        // Travelling selected wash. A custom UI ink is what the renderer will
        // paint, so the selected cell then takes the contrasting flat fill.
        let custom = self.font_preferences.text_color(super::FontTarget::Ui);
        let center = self.settings_design.tabs.center();
        let wash = [center - NAV_CELL * 0.5, NAV_Y, NAV_CELL, design::ROW_H];
        match custom {
            Some(rendered) => selected_chip(f, wash, 1., rendered),
            None => design::focus_wash(f, wash, 1., 1.),
        }
        for (index, title) in SETTINGS_TABS {
            let rect @ [x, y, width, height] = settings_nav_rect(index);
            let selected = self.settings_tab == index;
            let hover = self.settings_hover_amount(rect);
            if !selected && hover > 0. {
                design::focus_wash(f, rect, hover * 0.7, 1.);
            }
            let ink = if selected {
                custom.map_or(ACCENT, |rendered| contrasting_selection(rendered).1)
            } else if hover > 0. {
                self.settings_hover_style(rect).0
            } else {
                design::MUTED
            };
            let shift = if selected { motion::page::FOCUS_SHIFT_PX } else { 0. };
            tab_icon(f, index, x + 20. + shift, y + (height - 17.) * 0.5, color([ink[0], ink[1], ink[2]], 1.));
            f.styled_text(
                format!("settings_tab{index}"),
                title,
                [x + 52. + shift, y + (height - 27.) * 0.5, width - 60., 27.],
                19.,
                ink,
                TextStyle {
                    weight: if selected { Weight::BOLD } else { Weight::SEMIBOLD },
                    ..Default::default()
                },
            );
            self.buttons.push(Button {
                rect: settings_nav_hit_rect(index),
                action: Action::SettingsTab(index),
            });
        }
        // Input hint at the header's right; only the wording differs by platform.
        f.styled_text(
            "settings_nav_hint",
            if cfg!(target_os = "horizon") { "L / R 切换页面" } else { "Tab 移动焦点" },
            [NAV_X + NAV_W - 264., NAV_Y - 28., 264., 24.],
            15.,
            MUTED,
            TextStyle {
                right_aligned: true,
                ..Default::default()
            },
        );
    }

    /// Hairlines under the current tab's rows, in content-column coordinates.
    /// Row origins mirror the tab bodies' authored rows (old space, then mapped).
    fn draw_content_row_rules(&self, f: &mut Frame) {
        let switch = cfg!(target_os = "horizon");
        let rows: &[f32] = match (self.settings_tab, switch) {
            (0, true) => &[246., 310., 374., 438., 502., 566.],
            (0, false) => &[236., 290., 344., 398., 452., 506., 560.],
            (1, true) => &[228., 292., 356., 420., 484., 548.],
            (1, false) => &[236., 286., 336., 386., 436., 486., 536.],
            (2, true) => &[232., 296., 360., 424., 488., 552.],
            (2, false) => &[236., 290., 336., 382., 428., 474., 536.],
            (3, _) => &[473., 522., 570.],
            (5, true) => &[232., 296., 360., 424., 488.],
            (5, false) => &[232., 289., 346., 398.],
            _ => &[],
        };
        let control_h = if switch { 52. } else { 40. };
        for &y in rows {
            design::rule(f, CONTENT_X, map_y(y + control_h + 5.), CONTENT_W, 0.8);
        }
    }

    pub(super) fn draw_segmented_choices<const N: usize>(
        &mut self,
        frame: &mut Frame,
        id: &str,
        rail: Rect,
        choices: [(&str, Action); N],
        selected: usize,
        (position, pulse): (f32, f32),
    ) {
        let [x, y, w, h] = rail;
        let cell = (w - 6.) / N as f32;
        design::well(frame, rail, 1.);
        let left = x + 3. + cell * position;
        let stretch = cell * 0.02 * pulse;
        let chip = [
            (left - stretch).max(x + 3.),
            y + 3.,
            (cell + 2. * stretch).min(w - 6.),
            h - 6.,
        ];
        let rendered = self
            .font_preferences
            .text_color(super::FontTarget::Ui)
            .unwrap_or([INK[0], INK[1], INK[2]]);
        selected_chip(frame, chip, 1., rendered);
        let selected_ink = contrasting_selection(rendered).1;
        for (index, (caption, action)) in choices.into_iter().enumerate() {
            let rect = [x + 3. + cell * index as f32, y, cell, h];
            let (ink, scale, lift) = if index == selected {
                (selected_ink, 1., 0.)
            } else {
                let (ink, scale, lift) = self.settings_hover_style(rect);
                (if self.settings_hover_amount(rect) > 0. { ink } else { MUTED }, scale, lift)
            };
            frame.styled_text(
                format!("{id}{index}"),
                caption,
                [rect[0], y + (h - 23.) / 2. - lift, cell, 27.],
                17.,
                ink,
                TextStyle {
                    centered: true,
                    scale,
                    weight: if index == selected { Weight::BOLD } else { Weight::MEDIUM },
                    ..Default::default()
                },
            );
            self.buttons.push(Button {
                rect: settings_hit_rect(
                    rect,
                    if index == 0 {
                        if id == "transition_speed" { 70. } else { 23. }
                    } else {
                        0.
                    },
                    if index + 1 == N {
                        if id == "transition_speed" { 55. } else { 23. }
                    } else {
                        0.
                    },
                ),
                action,
            });
        }
    }

    pub(super) fn settings_button(
        &mut self,
        f: &mut Frame,
        id: &str,
        text: &str,
        rect: Rect,
        action: Action,
        enabled: bool,
        large: bool,
    ) {
        let drawn_at = (f.quads.len(), f.text.len());
        let pointer = self.content_pointer();
        let hover = enabled && contains(rect, pointer);
        design::well(f, rect, if enabled { 1. } else { 0.5 });
        if hover {
            design::focus_wash(f, rect, 0.8, 1.);
        }
        design::rounded(
            f,
            rect,
            design::tint(if hover { design::ACCENT } else { design::RULE }, 1.),
            design::RADIUS,
            1.,
        );
        f.styled_text(
            id,
            text,
            [rect[0] + 6., rect[1] + (rect[3] - 27.) * 0.5, rect[2] - 12., 27.],
            if large { 24. } else { 19. },
            if !enabled {
                design::ink_alpha(MUTED, 0.6)
            } else if hover {
                ACCENT
            } else {
                INK
            },
            TextStyle { weight: Weight::MEDIUM, centered: true, ..Default::default() },
        );
        if enabled {
            self.buttons.push(Button { rect, action: action.clone() });
            let scale = self.touch_press_scale(&action, rect[2]);
            super::touch::shrink_drawn(
                f,
                drawn_at,
                [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                scale,
            );
        }
    }
    pub(super) fn settings_slider_presented(
        &mut self,
        f: &mut Frame,
        id: &str,
        rect: Rect,
        target: SliderTarget,
        enabled: bool,
        displayed: f32,
    ) {
        let [x, y, width, height] = rect;
        let (min, max, step) = Self::slider_range(target);
        let value = self.slider_value(target);
        let displayed = displayed.clamp(min, max);
        let ratio = (displayed - min) / (max - min);
        let center_y = y + height * 0.5;
        let compact = matches!(target, SliderTarget::GamepadDeadzone | SliderTarget::GamepadScroll);
        let end_width = if compact { 24. } else { 34. };
        let value_width = if compact {
            44.
        } else if target == SliderTarget::TextSpeed {
            92.
        } else {
            60.
        };
        let control_width = width - value_width - 4.;
        let track = [x + end_width, y, control_width - 2. * end_width, height];
        let left = track[0] + SLIDER_END_INSET;
        let travel = track[2] - 2. * SLIDER_END_INSET;
        let filled = travel * ratio;
        let thumb_x = left + filled;
        let pointer = self.content_pointer();
        let interactive = enabled
            && self.settings_design.page.settled()
            && self.menu.pointer_ready()
            && self.panel.reset.is_none()
            && self.panel.dragging.is_none();
        let dragging = enabled && self.panel.dragging.is_some_and(|hit| hit.target == target);
        let active = dragging || (interactive && contains(track, pointer));

        // Flat well track, pine fill, paper thumb with a pine rim. No halo.
        design::well(f, [left, center_y - 3., travel, 6.], if enabled { 1. } else { 0.5 });
        let (accent, opacity) = if !enabled {
            ([design::MUTED[0], design::MUTED[1], design::MUTED[2]], 0.55)
        } else if active {
            (design::ACCENT, 1.)
        } else {
            (design::PINE, 1.)
        };
        let accent_rgb = accent;
        if filled > 0. {
            rounded_all_corners(
                f,
                [left, center_y - 3., filled, 6.],
                color(accent_rgb, opacity),
                (filled * 0.5).min(3.),
                0.,
            );
        }
        // Compact gamepad sliders (deadzone/scroll) keep their small thumb so
        // it fits their short rows; full-size rows take the redesign's 8→10.
        let radius = if compact {
            if dragging && !self.settings.no_window_animation { 6.5 } else { 5. }
        } else if self.settings.no_window_animation {
            if dragging { 10. } else { 8. }
        } else {
            let grow = self.settings_design.presented_thumb(&format!("{target:?}"), dragging);
            8. + 2. * grow
        };
        let thumb = [thumb_x - radius, center_y - radius, radius * 2., radius * 2.];
        rounded_all_corners(f, thumb, color(design::PAPER, opacity), radius, 0.);
        rounded_all_corners(f, thumb, color(accent_rgb, opacity), radius, 2.);

        for (suffix, glyph, left, delta, in_range) in [
            (
                "minus",
                if cfg!(target_os = "horizon") {
                    "-"
                } else {
                    "−"
                },
                x,
                -step,
                value > min,
            ),
            (
                "plus",
                "+",
                x + control_width - end_width,
                step,
                value < max,
            ),
        ] {
            let hit = [left, y, end_width, height];
            let step_enabled = enabled && in_range;
            let hover = step_enabled && interactive && contains(hit, pointer);
            f.styled_text(
                format!("{id}_{suffix}"),
                glyph,
                [left, center_y - 11., end_width, 27.],
                17.,
                if !step_enabled {
                    design::ink_alpha(MUTED, 0.45)
                } else if hover {
                    ACCENT
                } else {
                    INK
                },
                TextStyle {
                    weight: if hover { Weight::BOLD } else { Weight::MEDIUM },
                    centered: true,
                    ..Default::default()
                },
            );
            if step_enabled {
                self.buttons.push(Button {
                    rect: if target == SliderTarget::Opacity {
                        let (l, r) = if delta < 0. { (52., 0.) } else { (0., 52.) };
                        settings_hit_rect(hit, l, r)
                    } else {
                        hit
                    },
                    action: Action::Setting(Self::slider_change(target, delta)),
                });
            }
        }
        let label = match target {
            SliderTarget::GamepadScroll => if displayed.round() == 10. {
                "标准".to_owned()
            } else if displayed < 10. {
                "慢速".to_owned()
            } else {
                "快速".to_owned()
            },
            SliderTarget::TextSpeed => format!("{}字/秒", displayed.round() as u32),
            SliderTarget::FontColor(..) | SliderTarget::FontSize(_) => {
                (displayed.round() as u32).to_string()
            }
            _ => format!("{}%", (displayed * 100.).round() as u32),
        };
        f.styled_text(
            format!("{id}_value"),
            label,
            [x + width - value_width, center_y - if compact { 8. } else { 11. }, value_width, if compact { 18. } else { 27. }],
            if compact { 12. } else { 18. },
            if !enabled {
                design::ink_alpha(MUTED, 0.75)
            } else if active {
                ACCENT
            } else {
                INK
            },
            TextStyle {
                weight: Weight::SEMIBOLD,
                right_aligned: true,
                ..Default::default()
            },
        );
        if enabled {
            self.panel.sliders.push(SliderHit {
                rect: track,
                target,
            });
            self.buttons.push(Button {
                rect: if target == SliderTarget::Opacity {
                    settings_hit_rect(track, 0., 0.)
                } else {
                    track
                },
                action: Action::Slider(target),
            });
        }
    }

    fn draw_audition_row(
        &mut self,
        f: &mut Frame,
        id: &str,
        name: &str,
        rect: Rect,
        playing: bool,
        action: Option<Action>,
    ) {
        let [x, y, width, height] = rect;
        let (ink, scale, lift) = if action.is_some() {
            let (ink, scale, lift) = self.settings_hover_style(rect);
            (if playing { ACCENT } else { ink }, scale, lift)
        } else {
            (design::ink_alpha(MUTED, 0.75), 1., 0.)
        };
        let tint = color([ink[0], ink[1], ink[2]], f32::from(ink[3]) / 255.);
        let cx = x + 12.;
        let cy = y + height * 0.5 - lift;
        if playing {
            let half = 4.75 * scale;
            rounded_all_corners(
                f,
                [cx - half, cy - half, half * 2., half * 2.],
                tint,
                1.5,
                0.,
            );
        } else {
            let top = [cx - 4. * scale, cy - 5.5 * scale];
            let tip = [cx + 5. * scale, cy];
            let bottom = [top[0], cy + 5.5 * scale];
            line(f, top, tip, tint);
            line(f, tip, bottom, tint);
            line(f, bottom, top, tint);
        }
        let text_width = (width - 31.).min(152.);
        f.styled_text(
            id,
            name,
            [
                x + 31. + text_width * 0.5 * (scale - 1.),
                y + 7. - lift,
                text_width,
                30.,
            ],
            19.,
            ink,
            TextStyle {
                weight: if playing {
                    Weight::SEMIBOLD
                } else {
                    Weight::MEDIUM
                },
                scale,
                ..Default::default()
            },
        );
        if let Some(action) = action {
            self.buttons.push(Button { rect, action });
        }
    }

    pub(super) fn draw_audio_preview_controls(&mut self, f: &mut Frame) {
        label(
            f,
            "audition_heading",
            "试听",
            [850., 236., 295., 36.],
            23.,
            true,
        );
        let current = self.audio.active_preview_mix();
        for (index, (mode, name)) in [
            (PreviewMix::Music, "音乐"),
            (PreviewMix::Voice, "语音"),
            (PreviewMix::Both, "音乐与语音"),
        ]
        .into_iter()
        .enumerate()
        {
            let [x, y, width, height] = [850., 276. + index as f32 * 42., 295., 40.];
            let rect = [x, y, width, height];
            let playing = current == Some(mode);
            self.draw_audition_row(
                f,
                &format!("audio_preview{index}"),
                name,
                rect,
                playing,
                Some(Action::AudioPreview(mode)),
            );
            if playing {
                f.styled_text(
                    "audio_preview_status",
                    "正在试听",
                    [x + width - 94., y + 10., 91., 24.],
                    15.,
                    ACCENT,
                    TextStyle {
                        right_aligned: true,
                        ..Default::default()
                    },
                );
            }
        }
        let note = if !self.settings.audio.enabled[0] || self.settings.audio.volumes[0] <= 0. {
            "总音量已静音，请先开启。"
        } else {
            "最多试听 20 秒，再点当前项停止。"
        };
        f.text("audio_help", note, [850., 411., 295., 26.], 15., MUTED);
        design::rule(f, 850., 449., 295., 0.9);
        label(
            f,
            "mute_unfocused_label",
            "切换窗口时静音",
            [850., 473., 187., 30.],
            18.,
            false,
        );
        self.settings_toggle_at_end(
            f,
            "mute_unfocused",
            [850., 465., 295., 40.],
            self.settings.audio.mute_unfocused,
            SettingChange::MuteUnfocused,
        );
        f.text(
            "movie_audio_help",
            "影片音量为后续内容预设。",
            [850., 524., 295., 27.],
            15.,
            MUTED,
        );
    }

    /// Bottom operation row: saved note, scoped resets, input hints, return.
    pub(super) fn settings_footer(&mut self, f: &mut Frame) {
        design::rule(f, design::MARGIN, 632., 1280. - 2. * design::MARGIN, 1.);
        let tint = design::tint(design::PINE, 0.9);
        line(f, [70., 662.], [76., 668.], tint);
        line(f, [76., 668.], [86., 654.], tint);
        label(f, "settings_saved_note", "更改自动保存", [96., 652., 130., 30.], 16., true);
        let pointer = self.menu.local_point(false, self.cursor);
        for (id, caption, x, scope) in [
            (
                "settings_page_reset",
                "恢复本页默认",
                240.,
                ResetScope::Page(self.settings_tab),
            ),
            ("settings_reset", "恢复全部设置…", 420., ResetScope::All),
        ] {
            // The Switch system page is a read-only controller guide, and this reset
            // only restored keyboard bindings, so it is not offered there.
            if cfg!(target_os = "horizon") && matches!(scope, ResetScope::Page(4)) {
                continue;
            }
            if matches!(scope, ResetScope::All) && self.settings_tab != 4 {
                continue;
            }
            let rect = [x, 644., 168., 48.];
            let drawn_at = (f.quads.len(), f.text.len());
            let hover = contains(rect, pointer);
            design::well(f, rect, 1.);
            if hover {
                design::focus_wash(f, rect, 0.8, 1.);
            }
            design::rounded(
                f,
                rect,
                design::tint(if hover { design::ACCENT } else { design::RULE }, 1.),
                design::RADIUS,
                1.,
            );
            f.styled_text(
                id,
                caption,
                [x + 10., rect[1] + 11., rect[2] - 20., 26.],
                16.,
                if hover { ACCENT } else { MUTED },
                TextStyle { centered: true, weight: Weight::MEDIUM, ..Default::default() },
            );
            self.buttons.push(Button {
                rect: settings_hit_rect(rect, 8., 8.),
                action: Action::RequestReset(scope),
            });
            let scale = self.touch_press_scale(&Action::RequestReset(scope), rect[2]);
            super::touch::shrink_drawn(
                f,
                drawn_at,
                [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
                scale,
            );
        }
        f.text(
            "settings_footer_hint",
            if cfg!(target_os = "horizon") {
                "A 确认 · B 返回 · L / R 切换页面"
            } else {
                "Tab 焦点 · Enter 确认 · Esc 返回"
            },
            [604., 656., 340., 26.],
            15.,
            MUTED,
        );
        // One return button on both targets (the redesign retired the
        // desktop text-link + underline; keyboard/controller focus is the
        // shared overlay in draw_settings_overlay). The key caption inside
        // still follows controller_back_hint, as upstream had it.
        self.draw_switch_return_button(f);
    }

    /// Return control, one flat pine button on both targets; only the key
    /// caption differs: `controller_back_hint` (B on Switch, the bound Cancel
    /// label when a desktop gamepad is presenting), else Esc.
    pub(super) fn draw_switch_return_button(&mut self, f: &mut Frame) {
        let title = if self.previous == View::Title { "返回标题" } else { "返回游戏" };
        let rect = [968., 644., 248., 48.];
        let drawn_at = (f.quads.len(), f.text.len());
        let rendered = self
            .font_preferences
            .text_color(super::FontTarget::Ui)
            .unwrap_or([255, 255, 255]);
        let (fill, ink) = contrasting_selection(rendered);
        design::rounded(f, rect, color(fill, 1.), design::RADIUS, 0.);
        design::rounded(f, rect, design::tint(design::ACCENT, 1.), design::RADIUS, 1.);
        f.styled_text(
            "settings_return",
            title,
            [rect[0] + 20., rect[1] + 9., 150., 30.],
            20.,
            ink,
            TextStyle { weight: Weight::SEMIBOLD, ..Default::default() },
        );
        let key = [rect[0] + rect[2] - 56., rect[1] + 12., 40., 24.];
        design::rounded(f, key, color([20, 48, 40], 0.18), 6., 0.);
        f.styled_text(
            "settings_return_key",
            self.controller_back_hint().unwrap_or("Esc"),
            [key[0], key[1] + 2., key[2], 20.],
            14.,
            ink,
            TextStyle { centered: true, weight: Weight::BOLD, ..Default::default() },
        );
        self.buttons.push(Button { rect, action: Action::ReturnFromSettings });
        let scale = self.touch_press_scale(&Action::ReturnFromSettings, rect[2]);
        super::touch::shrink_drawn(
            f,
            drawn_at,
            [rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5],
            scale,
        );
    }
    pub(super) fn settings_content_start(&self, f: &Frame) -> (usize, usize, usize, usize) {
        self.settings_design.drawing_content.set(true);
        (f.quads.len(), f.text.len(), self.buttons.len(), self.panel.sliders.len())
    }
    pub(super) fn paint_settings_outgoing(&mut self, f: &mut Frame) -> bool {
        if self.settings.no_window_animation {
            self.settings_design.page.tick(0, false);
        }
        let outgoing = self.settings_design.page.paint_outgoing(f);
        if outgoing {
            self.settings_design.drawing_content.set(false);
        }
        outgoing
    }
    /// Map the tab body just drawn (old wide coordinates) into the content
    /// column: quads, text, buttons and slider hits move together, then the
    /// shared crossfade/stagger presents it. Inputs stay inert until settled.
    pub(super) fn finish_settings_content(
        &mut self,
        f: &mut Frame,
        start: (usize, usize, usize, usize),
    ) {
        self.settings_design.drawing_content.set(false);
        for quad in &mut f.quads[start.0..] {
            quad.rect = map_rect(quad.rect);
            quad.pivot = [map_x(quad.pivot[0]), map_y(quad.pivot[1])];
            quad.rounding = quad.rounding.map(|v| v * CONTENT_SX);
        }
        for text in &mut f.text[start.1..] {
            // Origin maps; the glyph run scales by presentation_scale (the same
            // mechanism the menu sheet transform uses), keeping shaping cached.
            text.rect[0] = map_x(text.rect[0]);
            text.rect[1] = map_y(text.rect[1]);
            text.presentation_scale *= CONTENT_SX;
            if let Some(clip) = &mut text.clip {
                *clip = map_rect(*clip);
            }
        }
        for button in &mut self.buttons[start.2..] {
            // Full-screen backdrops (font colour picker) stay full-screen.
            if button.rect[2] < 1200. {
                button.rect = map_rect(button.rect);
            }
        }
        for slider in &mut self.panel.sliders[start.3..] {
            slider.rect = map_rect(slider.rect);
        }
        if !self.settings_design.page.settled() {
            self.buttons.truncate(start.2);
            self.panel.sliders.truncate(start.3);
        }
        self.settings_design.page.finish(f, (start.0, start.1));
    }
    pub(super) fn draw_character_designer(&mut self, f: &mut Frame) {
        label(
            f,
            "voice_heading",
            "角色语音",
            [120., 235., 300., 34.],
            24.,
            true,
        );
        label(
            f,
            "voice_note",
            "选择角色，单独调整配音。",
            [489., 240., 660., 30.],
            16.,
            false,
        );
        let start = (f.quads.len(), f.text.len());
        let i = self.settings_design.character;
        let enabled = self.settings.audio.character_enabled[i];
        self.settings_design
            .volume
            .sync(self.settings.audio.character_volumes[i]);
        if self.settings.no_window_animation {
            self.settings_design.volume.tick(0, false);
            self.settings_design.voice.tick(0, false);
        }
        if !self.settings_design.voice.paint_outgoing(f) {
            let name = VOICE_CHARACTERS[i].name;
            design::well(f, [120., 279., 270., 270.], 1.);
            if let Some((resource, crop)) = PORTRAITS.get(i) {
                if let Some(art) = clannad_remake::assets::art(resource) {
                    f.image([125., 284., 260., 260.], art.texture, 1.);
                    f.quads.last_mut().unwrap().uv = [
                        crop[0] / art.size[0],
                        crop[1] / art.size[1],
                        crop[2] / art.size[0],
                        crop[3] / art.size[1],
                    ];
                }
            } else {
                label(
                    f,
                    "voice_portrait_placeholder",
                    "暂无头像",
                    [187., 391., 166., 35.],
                    21.,
                    false,
                );
            }
            design::rounded(
                f,
                [120., 279., 270., 270.],
                design::tint(design::RULE, 1.),
                design::RADIUS,
                1.,
            );
            label(
                f,
                "voice_selected_name",
                name,
                [120., 555., 280., 34.],
                25.,
                true,
            );
            f.text(
                "voice_status",
                if enabled {
                    "配音已开启"
                } else {
                    "配音已关闭"
                },
                [120., 590., 270., 22.],
                14.,
                MUTED,
            );
            self.settings_design.voice.finish_uniform(f, start);
        }
        label(
            f,
            "voice_enable_label",
            "角色配音",
            [489., 490., 170., 34.],
            20.,
            true,
        );
        self.settings_toggle(
            f,
            "character_enabled",
            640.,
            482.,
            enabled,
            SettingChange::CharacterEnabled(i),
        );
        label(
            f,
            "voice_volume_label",
            "相对音量",
            [489., 538., 150., 34.],
            20.,
            true,
        );
        self.settings_slider_presented(
            f,
            "character_volume",
            [640., 530., 505., 40.],
            SliderTarget::Character(i),
            enabled,
            self.settings_design.volume.value,
        );
        let playing = self.audio.previewing_character(i);
        let available = self.voice_preview_id(i).is_some();
        let audible = self.settings.audio.voice_gain(i as u8, true) > 0.;
        self.draw_audition_row(
            f,
            "character_preview",
            if playing {
                "停止试听"
            } else if !available {
                "暂无语音样本"
            } else if !audible {
                "已静音"
            } else {
                "试听配音"
            },
            [807., 482., 155., 40.],
            playing,
            (playing || available && audible).then_some(Action::VoicePreview(i)),
        );
        let restore_rect = [977., 482., 168., 40.];
        let (ink, scale, lift) = self.settings_hover_style(restore_rect);
        f.styled_text(
            "voice_restore",
            if cfg!(target_os = "horizon") {
                "恢复该角色默认"
            } else {
                "↶  恢复该角色默认"
            },
            [
                restore_rect[0],
                restore_rect[1] + 8. - lift,
                restore_rect[2],
                30.,
            ],
            18.,
            ink,
            TextStyle {
                weight: Weight::MEDIUM,
                centered: true,
                scale,
                ..Default::default()
            },
        );
        self.buttons.push(Button {
            rect: restore_rect,
            action: Action::RequestReset(ResetScope::Character(i)),
        });
        let note = if !self.settings.audio.enabled[0] || self.settings.audio.volumes[0] <= 0. {
            "总音量已静音，请在声音页面开启。"
        } else if self
            .settings
            .audio
            .bus_gain(crate::audio::AudioBus::Voice, true)
            <= 0.
        {
            "角色配音总开关已关闭，请在声音页面开启。"
        } else {
            "100% 为原始音量，可调整至 200%。更改只影响当前角色。"
        };
        f.text(
            "voice_volume_note",
            note,
            [489., 582., 660., 30.],
            15.,
            MUTED,
        );
        let viewport = [489., 281., 656., 146.];
        let viewport_bottom = viewport[1] + viewport[3];
        let scrolling =
            self.settings_design.voice_scroll != self.settings_design.voice_scroll_target;
        let voice_rendered = self
            .font_preferences
            .text_color(super::FontTarget::Ui)
            .unwrap_or([246, 255, 242]);
        let (voice_fill, voice_ink) = contrasting_selection(voice_rendered);
        for character in &VOICE_CHARACTERS {
            let i = usize::from(character.code);
            let [x, y, w, h] = [
                489. + (i % 4) as f32 * 167.,
                281. + (i / 4) as f32 * 38. - self.settings_design.voice_scroll,
                155.,
                // The row pitch is 38. On the Switch the whole row is the target; the
                // drawn chip stays 32 so neighbours do not overlap.
                if cfg!(target_os = "horizon") {
                    38.
                } else {
                    32.
                },
            ];
            let top = y.max(viewport[1]);
            let bottom = (y + h).min(viewport_bottom);
            if bottom <= top {
                continue;
            }
            let rect = [x, top, w, bottom - top];
            let (ink, scale, lift) = if scrolling {
                (INK, 1., 0.)
            } else {
                self.settings_hover_style(rect)
            };
            let selected = self.settings_design.character == i;
            if !selected {
                let amount = self.settings_hover_amount(rect);
                if amount > 0. {
                    design::focus_wash(f, rect, amount * 0.7, 1.);
                }
            }
            let mut text_ink = ink;
            if selected {
                let chip_width = (character.name.chars().count() as f32 * 17. + 24.) * scale;
                let center_y = y + h * 0.5 - lift;
                let chip_top = (center_y - 14.5 * scale).max(top);
                let chip_bottom = (center_y + 14.5 * scale).min(bottom);
                let chip_height = chip_bottom - chip_top;
                let chip = [
                    x + (w - chip_width) * 0.5,
                    chip_top,
                    chip_width,
                    chip_height,
                ];
                if chip_height > 0. {
                    let radius = chip_height * 0.5;
                    rounded_all_corners(f, chip, color(voice_fill, 1.), radius, 0.);
                    rounded_all_corners(f, chip, color(design::ACCENT, 1.), radius, 1.);
                }
                text_ink = voice_ink;
            }
            f.styled_text(
                format!("voice_select{i}"),
                character.name,
                [x, y + 4. - lift, w, 29.],
                17.,
                text_ink,
                TextStyle {
                    weight: if selected {
                        Weight::BOLD
                    } else {
                        Weight::MEDIUM
                    },
                    centered: true,
                    scale,
                    ..Default::default()
                },
            );
            f.text.last_mut().unwrap().clip = Some(viewport);
            self.buttons.push(Button {
                rect,
                action: Action::SelectVoice(i),
            });
        }
        f.rect([1153., 281., 3., 146.], design::tint(design::RULE, 0.8));
        f.rect(
            [
                1153.,
                281. + self.settings_design.voice_scroll / 38. * 29.,
                3.,
                117.,
            ],
            design::tint(design::ACCENT, 0.9),
        );
        label(
            f,
            "voice_scroll_hint",
            if cfg!(target_os = "horizon") {
                "上下拖动名单，或用右摇杆浏览全部 20 位角色"
            } else {
                "滚轮 / PgUp PgDn 浏览全部 20 位角色"
            },
            [489., 445., 660., 28.],
            14.,
            false,
        );
        design::rule(f, 489., 473., 656., 0.9);
    }

    /// Switch-only system page: controller reference artwork and default button mappings.
    /// Read-only; rebinding lives in the controller overlay.
    pub(super) fn draw_switch_guide(&mut self, f: &mut Frame) {
        label(
            f,
            "system_heading",
            "Switch 按键说明",
            [120., 235., 885., 36.],
            24.,
            true,
        );
        f.text.last_mut().unwrap().append_caption(
            "默认布局：A 确认 / B 返回。表中为默认按键，改键请打开手柄设置。",
            13.,
        );
        // The supplied artwork has a 2:1 aspect ratio. Keep the whole reference visible.
        f.image(
            [120., 305., 512., 256.],
            crate::render::SWITCH_GUIDE_TEXTURE,
            1.,
        );
        f.quads.last_mut().unwrap().rounding = [design::RADIUS, 0.];
        design::rounded(f, [120., 305., 512., 256.], design::tint(design::RULE, 1.), design::RADIUS, 1.);
        // --- button-to-action table (right), default Nintendo mapping ---
        // 14 rows must stay above the footer rule at y=613.
        let cfg = clannad_remake::gamepad::Config::default();
        for (i, action) in clannad_remake::gamepad::Action::ALL.iter().enumerate() {
            let y = 286. + i as f32 * 22.;
            f.text(
                format!("sw_act{i}"),
                action.title(),
                [660., y, 220., 20.],
                14.,
                INK,
            );
            design::rule(f, 660., y + 20., 500., 0.55);
            f.text(
                format!("sw_key{i}"),
                clannad_remake::gamepad::glyphs(cfg.binding(*action)),
                [890., y, 270., 20.],
                14.,
                MUTED,
            );
        }
    }
    pub(super) fn draw_system_designer(&mut self, f: &mut Frame) {
        if cfg!(target_os = "horizon") {
            self.draw_switch_guide(f);
            return;
        }
        self.draw_input_selector(f);
        if self.controller.system_pad {
            self.draw_gamepad_settings(f);
            return;
        }
        label(
            f,
            "system_heading",
            "键盘与鼠标说明",
            [120., 235., 615., 36.],
            24.,
            true,
        );
        f.text.last_mut().unwrap().append_caption(
            "点选键位，再按新键、点击鼠标或滚动滚轮。点「＋」可增加键位。",
            13.,
        );
        let reset = [1017., 235., 132., 31.];
        let modified = !self.settings.bindings.is_default();
        f.text(
            "reset_bindings",
            "恢复默认键位",
            [1040., 241., 110., 24.],
            14.,
            if modified { INK } else { [84, 113, 102, 160] },
        );
        if modified {
            if contains(reset, self.content_pointer()) {
                f.rect([1040., 262., 86., 1.], color(INPUT_SELECTED, 0.8));
            }
            self.buttons.push(Button {
                rect: reset,
                action: Action::RequestReset(ResetScope::Bindings),
            });
        }
        let mut keys = Vec::new();
        keys.push(("Esc".to_owned(), 10., 5., 40., 27.));
        for n in 1..=12 {
            keys.push((
                format!("F{n}"),
                98. + (n - 1) as f32 * 44.
                    + if n > 4 { 12. } else { 0. }
                    + if n > 8 { 12. } else { 0. },
                5.,
                40.,
                27.,
            ));
        }
        let rows: &[&[(&str, f32)]] = &[
            &[
                ("`", 1.),
                ("1", 1.),
                ("2", 1.),
                ("3", 1.),
                ("4", 1.),
                ("5", 1.),
                ("6", 1.),
                ("7", 1.),
                ("8", 1.),
                ("9", 1.),
                ("0", 1.),
                ("-", 1.),
                ("=", 1.),
                ("Backspace", 2.),
            ],
            &[
                ("Tab", 1.5),
                ("Q", 1.),
                ("W", 1.),
                ("E", 1.),
                ("R", 1.),
                ("T", 1.),
                ("Y", 1.),
                ("U", 1.),
                ("I", 1.),
                ("O", 1.),
                ("P", 1.),
                ("[", 1.),
                ("]", 1.),
                ("\\", 1.5),
            ],
            &[
                ("Caps", 1.75),
                ("A", 1.),
                ("S", 1.),
                ("D", 1.),
                ("F", 1.),
                ("G", 1.),
                ("H", 1.),
                ("J", 1.),
                ("K", 1.),
                ("L", 1.),
                (";", 1.),
                ("'", 1.),
                ("Enter", 2.25),
            ],
            &[
                ("Shift", 2.25),
                ("Z", 1.),
                ("X", 1.),
                ("C", 1.),
                ("V", 1.),
                ("B", 1.),
                ("N", 1.),
                ("M", 1.),
                (",", 1.),
                (".", 1.),
                ("/", 1.),
                ("Shift", 2.75),
            ],
            &[
                ("Ctrl", 1.5),
                ("Win", 1.),
                ("Alt", 1.25),
                ("Space", 6.25),
                ("Alt", 1.25),
                ("Win", 1.),
                ("Menu", 1.),
                ("Ctrl", 1.75),
            ],
        ];
        for (row, specs) in rows.iter().enumerate() {
            let mut x = 10.;
            for &(name, units) in *specs {
                keys.push((
                    name.to_owned(),
                    x,
                    45. + row as f32 * 40.,
                    units * 44. - 4.,
                    36.,
                ));
                x += units * 44.;
            }
        }
        for (row, names) in [["Ins", "Home", "PgUp"], ["Del", "End", "PgDn"]]
            .into_iter()
            .enumerate()
        {
            for (i, name) in names.into_iter().enumerate() {
                keys.push((
                    name.into(),
                    700. + i as f32 * 44.,
                    45. + row as f32 * 40.,
                    40.,
                    36.,
                ));
            }
        }
        keys.push(("↑".into(), 744., 165., 40., 36.));
        for (i, name) in ["←", "↓", "→"].into_iter().enumerate() {
            keys.push((name.into(), 700. + i as f32 * 44., 205., 40., 36.));
        }
        let pointer = self.content_pointer();
        let edit = self.inputs.edit.clone();
        let mapping = &self.settings.bindings;
        let group_for = |name: &str| {
            mapping
                .owner(name)
                .map(|(g, _)| g as usize)
                .or_else(|| fixed_group(name))
        };
        let hovered = keys
            .iter()
            .find(|(_, x, y, w, h)| contains(keyboard_rect(*x, *y, *w, *h), pointer))
            .map(|(s, ..)| s.as_str())
            .or_else(|| {
                MOUSE_AREAS
                    .iter()
                    .rev()
                    .find(|(r, _)| contains(*r, pointer))
                    .map(|(_, s)| *s)
            });
        design::well(f, [114., 276., 688., 318.], 1.);
        for (i, (x, caption, fill)) in [
            (128., "当前操作", color(INPUT_SELECTED, 1.)),
            (218., "已绑定", color(design::PAPER, 1.)),
            (296., "未绑定", color(design::PAPER, 0.55)),
        ]
        .into_iter()
        .enumerate()
        {
            let swatch = [x, 289., 10., 10.];
            rounded_all_corners(f, swatch, fill, 2., 0.);
            rounded_all_corners(f, swatch, design::tint(design::RULE, 1.), 2., 1.);
            f.text(
                format!("keyboard_legend{i}"),
                caption,
                [x + 15., 283., 68., 23.],
                12.,
                MUTED,
            );
        }
        f.text(
            "shortcut_action_column",
            "操作",
            [820., 278., 115., 20.],
            13.,
            MUTED,
        );
        f.text(
            "shortcut_key_column",
            "键位",
            [945., 278., 155., 20.],
            13.,
            MUTED,
        );
        let row_rect = |i: usize| {
            let gap = if i >= Shortcut::ALL.len() { 5. } else { 0. };
            [813., 302. + i as f32 * 26. + gap, 339., 26.]
        };
        design::rule(f, 817., row_rect(Shortcut::ALL.len())[1] - 3., 332., 0.9);
        let row_count = Shortcut::ALL.len() + FIXED_GUIDE.len();
        let active = edit
            .as_ref()
            .map(|e| e.group as usize)
            .or_else(|| hovered.and_then(group_for))
            .or_else(|| (0..row_count).find(|i| contains(row_rect(*i), pointer)))
            .unwrap_or(self.settings_design.shortcut);
        let specific = match &edit {
            Some(e) => e
                .conflict
                .as_deref()
                .or_else(|| mapping.get(e.group).get(e.slot).map(String::as_str)),
            None => hovered,
        };
        let selected_input =
            |input: &str| specific.map_or_else(|| group_for(input) == Some(active), |s| s == input);
        for (n, (name, x, y, w, h)) in keys.iter().enumerate() {
            let rect = keyboard_rect(*x, *y, *w, *h);
            let used = group_for(name);
            let selected = selected_input(name);
            let key_rendered = self
                .font_preferences
                .text_color(super::FontTarget::Ui)
                .unwrap_or(if selected {
                    [248, 255, 237]
                } else {
                    [INK[0], INK[1], INK[2]]
                });
            let (key_fill, key_ink) = contrasting_selection(key_rendered);
            rounded(
                f,
                rect,
                if selected {
                    color(key_fill, 1.)
                } else {
                    color(design::PAPER, if used.is_some() { 1. } else { 0.55 })
                },
                3.,
                0.,
            );
            rounded(
                f,
                rect,
                design::tint(if used.is_some() { design::PINE } else { design::RULE }, 1.),
                3.,
                0.8,
            );
            let size = if name.len() > 6 {
                8.
            } else if name.len() > 3 && rect[2] < 40. {
                9.
            } else {
                11.
            };
            let inset = ((rect[3] - size * 1.5) * 0.5).max(0.);
            f.styled_text(
                format!("keyboard_key{n}"),
                name,
                [rect[0], rect[1] + inset, rect[2], rect[3] - inset],
                size,
                if selected {
                    key_ink
                } else if used.is_some() {
                    INK
                } else {
                    design::ink_alpha(MUTED, 0.55)
                },
                TextStyle {
                    centered: true,
                    weight: if used.is_some() {
                        Weight::BOLD
                    } else {
                        Weight::NORMAL
                    },
                    ..Default::default()
                },
            );
            if bindings::supported(name) && (mapping.owner(name).is_some() || edit.is_some()) {
                self.buttons.push(Button {
                    rect,
                    action: Action::Binding(BindingAction::Input(name.clone())),
                });
            } else if let Some(index) = used {
                self.buttons.push(Button {
                    rect,
                    action: Action::SettingsShortcut(index),
                });
            }
        }
        draw_mouse_guide(f, selected_input);
        for (rect, input) in MOUSE_AREAS {
            self.buttons.push(Button {
                rect,
                action: Action::Binding(BindingAction::Input(input.into())),
            });
        }
        for i in 0..row_count {
            let rect = row_rect(i);
            let y = rect[1];
            if i == active {
                design::focus_wash(f, rect, 1., 1.);
            }
            self.buttons.push(Button {
                rect,
                action: Action::SettingsShortcut(i),
            });
            if let Some(&group) = Shortcut::ALL.get(i) {
                let inputs = mapping.get(group);
                let captions: Vec<_> = inputs
                    .iter()
                    .enumerate()
                    .map(|(slot, input)| {
                        if edit
                            .as_ref()
                            .is_some_and(|e| e.group == group && slot == e.slot)
                        {
                            "录入中"
                        } else if input == "WheelDown"
                            && group == Shortcut::Advance
                            && !self.settings.wheel_advance
                        {
                            "滚轮↓(关)"
                        } else {
                            bindings::label(input)
                        }
                    })
                    .collect();
                let widths: Vec<f32> = captions
                    .iter()
                    .map(|s| {
                        s.chars()
                            .map(|c| if c.is_ascii() { 8. } else { 13. })
                            .sum::<f32>()
                            + 8.
                    })
                    .collect();
                let scale = (180. / widths.iter().sum::<f32>().max(1.)).min(1.);
                let mut x = 943.;
                for (slot, (caption, width)) in captions.iter().zip(widths).enumerate() {
                    let w = width * scale;
                    let hit = [x, y, w, rect[3]];
                    label(
                        f,
                        &format!("shortcut_{i}_slot{slot}"),
                        caption,
                        [x + 2., y + 5., w - 2., 20.],
                        12. * scale,
                        true,
                    );
                    f.rect(
                        [x + 2., y + 21., (w - 5.).max(3.), 0.75],
                        color(INPUT_SELECTED, 0.65),
                    );
                    self.buttons.push(Button {
                        rect: hit,
                        action: Action::Binding(BindingAction::Edit(group, slot)),
                    });
                    x += w;
                }
                if inputs.is_empty() {
                    label(
                        f,
                        &format!("shortcut_empty{i}"),
                        "未绑定",
                        [945., y + 5., 100., 19.],
                        12.,
                        false,
                    );
                }
                label(
                    f,
                    &format!("shortcut_title{i}"),
                    group.title(),
                    [820., y + 4., 121., 22.],
                    13.,
                    false,
                );
                let add = [1126., y, 26., rect[3]];
                let full = inputs.len() >= bindings::LIMIT;
                label(
                    f,
                    &format!("shortcut_add{i}"),
                    if full { "5/5" } else { "＋" },
                    [1128., y + 3., 24., 22.],
                    if full { 12. } else { 16. },
                    false,
                );
                if !full {
                    self.buttons.push(Button {
                        rect: add,
                        action: Action::Binding(BindingAction::Edit(group, inputs.len())),
                    });
                }
            } else {
                let (key, title, _) = FIXED_GUIDE[i - Shortcut::ALL.len()];
                label(
                    f,
                    &format!("shortcut_key{i}"),
                    key,
                    [945., y + 5., 202., 21.],
                    12.,
                    true,
                );
                label(
                    f,
                    &format!("shortcut_title{i}"),
                    title,
                    [820., y + 4., 121., 22.],
                    13.,
                    false,
                );
            }
        }
        design::rule(f, 127., 507., 661., 0.9);
        if let Some(edit) = edit {
            let old = mapping.get(edit.group).get(edit.slot);
            let mut tools = vec![("取消", BindingAction::Cancel)];
            let (title, hint) = if let Some(input) = edit.conflict.as_ref() {
                let (other, _) = mapping.owner(input).unwrap();
                let hint = if let Some(old) = old.filter(|s| other.accepts(s)) {
                    tools.push(("交换按键", BindingAction::Confirm));
                    format!(
                        "交换后，「{}」改用 {}。",
                        other.title(),
                        bindings::label(old)
                    )
                } else {
                    tools.push(("改绑到这里", BindingAction::Confirm));
                    format!("改绑后，这个键将用于「{}」。", edit.group.title())
                };
                (
                    format!("{} 已用于「{}」", bindings::label(input), other.title()),
                    hint,
                )
            } else {
                if old.is_some() {
                    tools.push(("解除绑定", BindingAction::Remove));
                }
                (
                    format!("为「{}」设置键位", edit.group.title()),
                    edit.hint.into(),
                )
            };
            label(
                f,
                "keyboard_detail_key",
                &title,
                [129., 517., 485., 29.],
                18.,
                true,
            );
            label(
                f,
                "keyboard_detail",
                &hint,
                [129., 552., 485., 28.],
                14.,
                false,
            );
            for (i, (text, action)) in tools.into_iter().enumerate() {
                let rect = [
                    740. - i as f32 * 87.,
                    534.,
                    if i == 0 { 54. } else { 81. },
                    30.,
                ];
                rounded(f, rect, control(false), 4., 0.);
                if edit.focused_tool == Some(i) {
                    rounded(f, rect, color(INPUT_SELECTED, 0.85), 4., 1.);
                }
                label(
                    f,
                    &format!("binding_tool{i}"),
                    text,
                    [rect[0] + 9., rect[1] + 4., rect[2] - 9., 24.],
                    14.,
                    true,
                );
                self.buttons.push(Button {
                    rect,
                    action: Action::Binding(action),
                });
            }
        } else {
            let (key, description) = if let Some(input) = hovered.filter(|s| group_for(s).is_none())
            {
                (
                    bindings::label(input).to_owned(),
                    "未绑定。点目标操作旁的「＋」可增加键位。",
                )
            } else if let Some(&group) = Shortcut::ALL.get(active) {
                let inputs = mapping.get(group);
                let key = hovered
                    .map(|s| bindings::label(s).to_owned())
                    .unwrap_or_else(|| {
                        inputs
                            .iter()
                            .map(|s| bindings::label(s))
                            .collect::<Vec<_>>()
                            .join(" / ")
                    });
                let note = if hovered == Some("WheelDown")
                    && group == Shortcut::Advance
                    && !self.settings.wheel_advance
                {
                    "当前已关闭滚轮向下推进，可在「阅读与操作」中开启。"
                } else {
                    GROUP_NOTES[active]
                };
                (key, note)
            } else {
                let (k, _, desc) = FIXED_GUIDE[active - Shortcut::ALL.len()];
                (k.into(), desc)
            };
            label(
                f,
                "keyboard_detail_key",
                &key,
                [129., 517., 651., 31.],
                18.,
                true,
            );
            label(
                f,
                "keyboard_detail",
                description,
                [129., 552., 651., 32.],
                14.,
                false,
            );
        }
    }
}

const GROUP_NOTES: [&str; 8] = [
    "显示本句全文，再次使用时进入下一句。",
    "隐藏对话框，再次使用时重新显示。",
    "回到上一句对话。",
    "按住时连续快进，松开后恢复正常阅读。",
    "阅读时打开暂停菜单。",
    "将当前进度写入快速存档位。",
    "回到最近一次快速存档的位置。",
    "在窗口与全屏之间切换。",
];
const FIXED_GUIDE: [(&str, &str, &str); 3] = [
    ("↑ / ↓", "选择选项或菜单", "在剧情选项和菜单之间移动选择。"),
    (
        "Tab / Shift+Tab",
        "切换设置焦点",
        "Tab 前往下一项，Shift+Tab 返回上一项。",
    ),
    (
        "← → / Home End",
        "调整设置滑块",
        "左右键调整滑块，Home / End 移到两端。",
    ),
];
fn fixed_group(input: &str) -> Option<usize> {
    Some(
        Shortcut::ALL.len()
            + match input {
                "↑" | "↓" => 0,
                "Tab" | "Shift" => 1,
                "←" | "→" | "Home" | "End" => 2,
                _ => return None,
            },
    )
}
// Approved canonical sprites, cropped in UV space without modifying artwork.
pub(super) const PORTRAITS: [(&str, [f32; 4]); 18] = [
    ("CGNG10", [306.0, 45.0, 850.0, 850.0]),
    ("CGKY10", [338.0, 37.0, 850.0, 850.0]),
    ("CGKT15B", [299.0, 53.0, 850.0, 850.0]),
    ("CGTM10", [362.0, 46.0, 850.0, 850.0]),
    ("CGFU10", [240.0, 197.0, 850.0, 850.0]),
    ("CGYK10", [302.0, 75.0, 850.0, 850.0]),
    ("CGRY10", [282.0, 74.0, 850.0, 850.0]),
    ("CGSH10", [206.0, 5.0, 850.0, 850.0]),
    ("CGMS10", [320.0, 2.0, 850.0, 850.0]),
    ("CGAK10", [296.0, 0.0, 850.0, 850.0]),
    ("CGSN10", [276.0, 0.0, 850.0, 850.0]),
    ("CGKO10", [302.0, 89.0, 850.0, 850.0]),
    ("CGME10", [300.0, 209.0, 850.0, 850.0]),
    ("CGTS10", [404.0, 83.0, 850.0, 850.0]),
    ("CGYS12", [309.0, 0.0, 850.0, 850.0]),
    ("CGKP10", [319.0, 5.0, 850.0, 850.0]),
    ("CGNY10", [328.0, 0.0, 850.0, 850.0]),
    ("CGBT10", [425.0, 192.0, 590.0, 590.0]),
];

#[cfg(test)]
mod tests {
    use super::super::tests::temporary_ui;
    use super::*;
    use winit::keyboard::{Key, NamedKey};

    #[test]
    fn switch_tabs_share_navigation_geometry_and_clear_the_first_row() {
        let (mut ui, path) = temporary_ui("switch-tab-geometry");
        ui.buttons.clear();
        let mut frame = Frame::default();
        ui.draw_switch_tabs(&mut frame);
        // Rail well behind the six horizontal cells, above the content column.
        assert_eq!(
            frame.quads[0].rect,
            [NAV_X - 8., NAV_Y - 8., NAV_W + 16., design::ROW_H + 16.]
        );
        // The content mapping is 1:1 in both axes (no picture flattening).
        assert_eq!(CONTENT_SX, 1.);
        assert_eq!(CONTENT_SY, 1.);
        for (index, _) in SETTINGS_TABS {
            let hit = settings_nav_hit_rect(index);
            let button = ui
                .buttons
                .iter()
                .find(|button| matches!(button.action, Action::SettingsTab(tab) if tab == index))
                .unwrap();
            assert_eq!(button.rect, hit);
            assert!(
                hit[1] + hit[3] <= CONTENT_TOP,
                "tab rail overlaps the content column"
            );
            assert!(hit[3] >= 56., "tab cell keeps a finger-sized height");
            let label = frame
                .text
                .iter()
                .find(|text| text.id == format!("settings_tab{index}"))
                .unwrap();
            assert!(label.rect[0] >= hit[0]);
            assert!(label.rect[1] >= hit[1]);
            assert!(label.rect[0] + label.rect[2] <= hit[0] + hit[2]);
            assert!(label.rect[1] + label.rect[3] <= hit[1] + hit[3]);
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn mouse_guide_links_to_keyboard_actions_without_operating_the_story() {
        let (mut ui, path) = temporary_ui("system-mouse-guide");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Settings));
        ui.settings.no_window_animation = true;
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(4));
        let before = ui.director.snapshot();
        let node = ui.engine.node().id.clone();
        for (point, shortcut, keys) in [
            ((844., 291.), 0, "左键"),
            ((880., 291.), 4, "右键"),
            ((862., 286.), 1, "中键"),
            ((862., 267.), 2, "滚轮↑"),
            ((862., 309.), 0, "滚轮↓"),
        ] {
            ui.pointer_moved(point);
            let frame = ui.frame();
            assert_eq!(
                frame
                    .text
                    .iter()
                    .find(|t| t.id == "keyboard_detail_key")
                    .unwrap()
                    .value,
                keys
            );
            ui.mouse_pressed(winit::event::MouseButton::Left);
            ui.mouse_released(winit::event::MouseButton::Left, &[]);
            assert_eq!(ui.settings_design.shortcut, shortcut);
            assert!(ui.inputs.edit.is_some());
            ui.key_pressed(&Key::Named(NamedKey::Escape));
            assert_eq!(ui.view, View::Settings);
            assert!(!ui.hidden);
            assert_eq!(ui.engine.node().id, node);
            assert_eq!(ui.director.snapshot(), before);
        }
        ui.settings.wheel_advance = false;
        let frame = ui.frame();
        assert!(
            frame
                .text
                .iter()
                .find(|t| t.id == "keyboard_detail")
                .unwrap()
                .value
                .contains("已关闭")
        );
        assert!(
            frame
                .text
                .iter()
                .find(|t| t.id == "shortcut_0_slot2")
                .unwrap()
                .value
                .contains("(关)")
        );
        ui.settings.wheel_advance = true;
        let frame = ui.frame();
        assert!(
            !frame
                .text
                .iter()
                .find(|t| t.id == "keyboard_detail")
                .unwrap()
                .value
                .contains("已关闭")
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn scene_independent_surface_and_sequential_latest_tab_transition() {
        let (mut ui, path) = temporary_ui("settings-native-surface");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(800, true);
        let first = ui.frame();
        // Opaque ivory paper, no glass/glow shapes anywhere on the page.
        assert!(first.quads.iter().any(|q| q.texture == 0 && q.tint == design::tint(design::PAPER, 1.)));
        assert!(first.quads.iter().all(|q| ![1., 2., 3., 12., 13.].contains(&q.shape)));
        assert!(!first.text.iter().any(|t| t.id.starts_with("display_size")));
        let mut surface = Frame::default();
        ui.settings_surface(&mut surface, [70., 55., 1140., 610.]);
        let daylight = surface.quads[0].clone();
        ui.director.state.resource = "BG021A".into();
        let mut other = Frame::default();
        ui.settings_surface(&mut other, [70., 55., 1140., 610.]);
        assert_eq!(daylight.texture, other.quads[0].texture);
        assert_eq!(daylight.tint, other.quads[0].tint);
        ui.perform(Action::SettingsTab(1));
        ui.settings_design.tick(70, true);
        let outgoing = ui.frame();
        let alpha = outgoing
            .text
            .iter()
            .find(|t| t.id == "display_mode_label")
            .unwrap()
            .color[3];
        ui.perform(Action::SettingsTab(2)); // Latest request replaces the pending page.
        let rapid = ui.frame();
        assert_eq!(
            alpha,
            rapid
                .text
                .iter()
                .find(|t| t.id == "display_mode_label")
                .unwrap()
                .color[3]
        );
        assert!(!rapid.text.iter().any(|t| t.id == "text_speed_label"));
        assert!(ui.panel.sliders.is_empty());
        ui.settings_design.tick(71, true);
        let incoming = ui.frame();
        assert!(!incoming.text.iter().any(|t| t.id == "display_mode_label"));
        assert!(
            incoming
                .text
                .iter()
                .any(|t| t.id == "audio_master_label" || t.id.starts_with("audio_label"))
        );
        assert!(ui.panel.sliders.is_empty());
        ui.settings_design.tick(260, true);
        ui.frame();
        assert!(
            ui.panel
                .sliders
                .iter()
                .any(|s| s.target == SliderTarget::Audio(crate::audio::AudioBus::Music))
        );
        if path.exists() {
            std::fs::remove_dir_all(path).unwrap();
        }
    }

    #[test]
    fn character_switch_keeps_controls_live_and_interpolates_only_the_presentation() {
        let (mut ui, path) = temporary_ui("voice-volume-interpolation");
        ui.change_setting(SettingChange::CharacterVolume(0, -0.6));
        ui.change_setting(SettingChange::CharacterVolume(1, 0.6));
        ui.change_setting(SettingChange::CharacterVolume(2, -0.1));
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(3));
        ui.menu.tick(1000, true);
        ui.settings_design.tick(400, true);
        let initial = ui.frame();
        let controls = ["voice_enable_label", "voice_volume_label", "voice_restore"];
        let positions: Vec<_> = controls
            .iter()
            .map(|id| initial.text.iter().find(|t| t.id == *id).unwrap().rect)
            .collect();
        let value = |frame: &Frame| {
            frame
                .text
                .iter()
                .find(|t| t.id == "character_volume_value")
                .unwrap()
                .value
                .clone()
        };
        assert_eq!(value(&initial), "40%");
        let saved = std::fs::read(&ui.settings_path).unwrap();
        ui.perform(Action::SelectVoice(1));
        let switched = ui.frame();
        assert_eq!(value(&switched), "40%");
        for (id, rect) in controls.iter().zip(&positions) {
            let text = switched.text.iter().find(|t| t.id == *id).unwrap();
            assert_eq!(&text.rect, rect);
            assert_eq!(text.color[3], 255);
        }
        assert!(
            ui.panel
                .sliders
                .iter()
                .any(|s| s.target == SliderTarget::Character(1))
        );
        ui.settings_design.tick(60, true);
        let early = ui.frame();
        assert_eq!(value(&early), "50%");
        ui.settings_design.tick(60, true);
        assert_eq!(value(&ui.frame()), "115%");
        assert!((ui.settings.audio.character_volumes[1] - 1.6).abs() < 0.001);
        assert_eq!(std::fs::read(&ui.settings_path).unwrap(), saved);
        ui.perform(Action::SelectVoice(2)); // Reverse from the value currently on screen.
        assert_eq!(value(&ui.frame()), "115%");
        ui.settings_design.tick(120, true);
        assert_eq!(value(&ui.frame()), "99%");
        assert_eq!(std::fs::read(&ui.settings_path).unwrap(), saved);
        let slider = *ui
            .panel
            .sliders
            .iter()
            .find(|s| s.target == SliderTarget::Character(2))
            .unwrap();
        ui.pointer_moved((
            slider.rect[0] + 8. + (slider.rect[2] - 16.) * 0.35,
            slider.rect[1] + 18.,
        ));
        ui.slider_pressed();
        assert_eq!(value(&ui.frame()), "70%");
        assert_eq!(std::fs::read(&ui.settings_path).unwrap(), saved);
        assert!(ui.finish_slider());
        let persisted = crate::settings::Settings::load(&ui.settings_path).unwrap();
        for (actual, expected) in persisted.audio.character_volumes[..3]
            .iter()
            .zip([0.4, 1.6, 0.7])
        {
            assert!((actual - expected).abs() < 0.001);
        }
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn selected_character_volume_scroll_and_scoped_reset_persist() {
        let (mut ui, path) = temporary_ui("settings-native-voices");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.perform(Action::Open(View::Settings));
        ui.settings.no_window_animation = true;
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(3));
        ui.frame();
        ui.perform(Action::SelectVoice(1));
        ui.change_setting(SettingChange::CharacterVolume(1, 0.7));
        ui.change_setting(SettingChange::CharacterEnabled(1));
        ui.perform(Action::SelectVoice(0));
        ui.change_setting(SettingChange::CharacterVolume(0, -0.3));
        let saved = crate::settings::Settings::load(&ui.settings_path).unwrap();
        assert!((saved.audio.character_volumes[1] - 1.7).abs() < 0.001);
        assert!(!saved.audio.character_enabled[1]);
        assert!((saved.audio.character_volumes[0] - 0.7).abs() < 0.001);
        ui.perform(Action::RequestReset(ResetScope::Character(1)));
        ui.perform(Action::ConfirmReset);
        assert_eq!(ui.settings.audio.character_volumes[1], 1.);
        assert!(ui.settings.audio.character_enabled[1]);
        assert!((ui.settings.audio.character_volumes[0] - 0.7).abs() < 0.001);
        ui.settings_key(&Key::Named(NamedKey::PageDown));
        ui.settings_design.tick(0, false);
        let f = ui.frame();
        assert!(
            ui.buttons
                .iter()
                .any(|b| matches!(b.action, Action::SelectVoice(19)))
        );
        for t in f.text.iter().filter(|t| {
            t.id.strip_prefix("voice_select")
                .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
        }) {
            assert!(t.clip.is_some());
        }
        ui.perform(Action::SelectVoice(19));
        let f = ui.frame();
        assert!(f.text.iter().any(|t| t.id == "voice_portrait_placeholder"));
        ui.perform(Action::ReturnFromSettings);
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, "hill.question");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn vertical_rail_and_mapped_content_hits_agree() {
        let (mut ui, path) = temporary_ui("settings-rail-layout");
        ui.perform(Action::Open(View::Settings));
        ui.settings.no_window_animation = true;
        ui.menu.tick(1000, false);
        ui.settings_design.tick(1000, false);
        let frame = ui.frame();
        assert!(frame.text.iter().any(|t| t.id == "panel_heading" && t.value == "环境设置"));
        assert!(frame.text.iter().any(|t| t.id == "settings_footer_hint"));
        for (index, _) in SETTINGS_TABS {
            let button = ui
                .buttons
                .iter()
                .find(|b| matches!(b.action, Action::SettingsTab(tab) if tab == index))
                .unwrap();
            assert_eq!(button.rect, settings_nav_hit_rect(index));
            assert!(button.rect[0] + button.rect[2] < CONTENT_X);
        }
        // Every content control was mapped into the column right of the rail.
        assert!(ui.panel.sliders.iter().all(|s| s.rect[0] >= CONTENT_X));
        assert!(
            ui.buttons
                .iter()
                .filter(|b| matches!(b.action, Action::Setting(_) | Action::Slider(_)))
                .all(|b| b.rect[0] >= CONTENT_X - 60.)
        );
        let back = ui
            .buttons
            .iter()
            .find(|b| matches!(b.action, Action::ReturnFromSettings))
            .unwrap();
        assert!(back.rect[1] >= 632. && back.rect[0] + back.rect[2] <= 1216.);
        std::fs::remove_dir_all(path).ok();
    }
}
