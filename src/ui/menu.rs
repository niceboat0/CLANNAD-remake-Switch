//! Scene-aware menu surfaces and a reversible, presentation-only drawer clock.
//!
//! The pause menu is one centred "winter letter" paper (see `design.rs`) shared
//! by desktop and Switch: eight rows, hairlines, a focus wash. Only the surface
//! clock/offset plumbing below is platform-aware (finger-follow on Switch); the
//! composition, hit rects and motion language are identical everywhere.
use super::*;
use crate::render::{Quad, Text};
use glyphon::Weight;
use std::collections::HashMap;
use winit::keyboard::{Key, NamedKey};

pub(super) fn is_menu(view: View) -> bool {
    !matches!(
        view,
        View::Play
            | View::Title
            | View::Extras
            | View::LegacyImport
            | View::MusicRoom
            | View::CgGallery
            | View::Achievements
            | View::Timeline
    )
}
/// Centred pause paper, 560 wide; its centre is the screen centre. Height
/// fits the shared geometry: header, eight `ROW_H + ROW_GAP` rows, footer.
const PANEL: Rect = [360., 24., 560., 672.];
const SHEET: Rect = [70., 55., 1140., 610.];
/// Inner margin of the paper; rows and header share this column. Matches
/// `design::MARGIN`, like the full-screen pages.
const PANEL_PAD: f32 = 64.; // == design::MARGIN
/// Row tops: header (20 pad + `page_header`'s 96) then eight rows on the
/// shared `ROW_H + ROW_GAP` pitch.
const ROWS: [f32; 8] = [140., 202., 264., 326., 388., 450., 512., 574.];
/// The unified pause entries: the union of the old desktop drawer (6) and the
/// Switch grid (8). Quick save/load, previously Switch-only, are now everywhere.
const PAUSE_LABELS: [&str; 8] = [
    "继续阅读",
    "保存",
    "读取",
    "历史记录",
    "环境设置",
    "快速保存",
    "快速读取",
    "返回标题",
];

/// Hit rect (and resting drawn rect) of pause row `index`.
fn pause_row_rect(index: usize) -> Rect {
    [
        PANEL[0] + PANEL_PAD,
        ROWS[index.min(ROWS.len() - 1)],
        PANEL[2] - PANEL_PAD * 2.,
        super::design::ROW_H,
    ]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Palette {
    pub dark: bool,
    pub paper: [f32; 3],
    pub ink: [u8; 4],
}
impl Palette {
    fn from_rgb(pixels: impl Iterator<Item = [u8; 3]>) -> Self {
        let mut values = Vec::new();
        let mut sum = [0f32; 3];
        for rgb in pixels {
            let linear = rgb.map(|v| {
                let c = v as f32 / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            });
            values.push(linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722);
            for i in 0..3 {
                sum[i] += rgb[i] as f32;
            }
        }
        if values.is_empty() {
            return Self::from_rgb(std::iter::once([0, 0, 0]));
        }
        values.sort_by(f32::total_cmp);
        let count = values.len() as f32;
        let dark =
            values[values.len() / 2] * 0.65 + values.iter().sum::<f32>() / count * 0.35 < 0.18;
        Self {
            dark,
            paper: sum.map(|v| {
                if dark {
                    (v / count * 0.28 + 5.) / 255.
                } else {
                    (v / count * 0.08 + 230.) / 255.
                }
            }),
            ink: if dark {
                [255, 255, 255, 255]
            } else {
                [12, 22, 32, 255]
            },
        }
    }
    fn tint(self, alpha: f32) -> [f32; 4] {
        // Artwork and blend targets are sRGB; tint uniforms are linear RGB.
        let linear = self.paper.map(|c| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        [linear[0], linear[1], linear[2], alpha]
    }
    fn line(self, alpha: f32) -> [f32; 4] {
        if self.dark {
            [0.70, 0.82, 0.91, alpha]
        } else {
            [0.34, 0.47, 0.57, alpha]
        }
    }
}

#[derive(Clone)]
struct Layer {
    quads: Vec<Quad>,
    text: Vec<Text>,
    overlay: Option<(usize, usize)>,
    pause: bool,
    stationary: Option<(usize, usize)>,
}
#[derive(Clone, Copy)]
struct SurfaceTransform {
    center: [f32; 2],
    dx: f32,
    dy: f32,
    scale: f32,
}
impl SurfaceTransform {
    fn point(self, point: [f32; 2]) -> [f32; 2] {
        [
            self.center[0] + (point[0] - self.center[0]) * self.scale + self.dx,
            self.center[1] + (point[1] - self.center[1]) * self.scale + self.dy,
        ]
    }
    fn rect(self, rect: Rect) -> Rect {
        let [x, y] = self.point([rect[0], rect[1]]);
        [x, y, rect[2] * self.scale, rect[3] * self.scale]
    }
    fn inverse_point(self, point: (f32, f32)) -> (f32, f32) {
        (
            self.center[0] + (point.0 - self.center[0] - self.dx) / self.scale,
            self.center[1] + (point.1 - self.center[1] - self.dy) / self.scale,
        )
    }
}
/// How a Switch sheet moves. Desktop keeps the soft scale-and-fade.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelSlide {
    Soft,
    /// History, off the top.
    FromTop,
    /// Settings, archive and fonts, off the right.
    FromRight,
}
struct SurfaceMotion {
    amount: f32,
    target: f32,
    from: f32,
    elapsed: f32,
    scale: f32,
    from_scale: f32,
    /// Finger-release settle length. 0 uses the nominal clock.
    coast: f32,
}
impl Default for SurfaceMotion {
    fn default() -> Self {
        Self {
            amount: 0.,
            target: 0.,
            from: 0.,
            elapsed: 0.,
            scale: 1.,
            from_scale: 1.,
            coast: 0.,
        }
    }
}
impl SurfaceMotion {
    fn change(&mut self, visible: bool, animate: bool, pause: bool) {
        let target = if visible { 1. } else { 0. };
        if target != self.target {
            self.from = self.amount;
            self.target = target;
            self.elapsed = 0.;
            if visible && self.amount == 0. {
                self.scale = if pause { 0.94 } else { 0.92 };
            }
            self.from_scale = self.scale;
            self.coast = 0.;
        }
        if !animate {
            self.amount = target;
            self.scale = 1.;
            self.coast = 0.;
        }
    }
    /// Return unused time so the next surface can start in the same frame.
    fn tick(&mut self, delta: f32, animate: bool, pause: bool) -> f32 {
        if !animate {
            self.amount = self.target;
            self.scale = 1.;
            return delta;
        }
        if self.amount == self.target && (self.target == 0. || self.scale == 1.) {
            return delta;
        }
        let entering = self.target > 0.;
        // The pause paper runs on the shared page clock (motion::page) with
        // ease_in_out on both platforms, like the other letter pages.
        let nominal = if pause {
            if entering {
                super::motion::page::enter_ms()
            } else {
                super::motion::page::leave_ms()
            }
        } else {
            super::motion::surface_ms(entering, pause)
        };
        let duration = if self.coast > 0. { self.coast } else { nominal };
        let used = delta.min((duration - self.elapsed).max(0.));
        self.elapsed += used;
        if pause || super::motion::console_motion() {
            // Ease-in-out across the whole clock. The old exit spent its
            // first 110 ms on a front-loaded shrink, which read as a snap.
            let t = (self.elapsed / duration).min(1.);
            let ease = super::motion::ease_in_out(t);
            if entering {
                self.amount = self.from + (self.target - self.from) * ease;
                self.scale = self.from_scale + (1. - self.from_scale) * ease;
            } else {
                self.scale = self.from_scale + (0.96 - self.from_scale) * ease;
                self.amount = self.from * (1. - ease);
            }
            if t >= 1. {
                self.coast = 0.;
            }
        } else if entering {
            let t = (self.elapsed / duration).min(1.);
            let ease = 1. - (1. - t).powi(3);
            self.amount = self.from + (self.target - self.from) * ease;
            self.scale = self.from_scale + (1. - self.from_scale) * ease;
        } else {
            let shrink = (self.elapsed / 110.).min(1.);
            self.scale = self.from_scale + (0.94 - self.from_scale) * (1. - (1. - shrink).powi(3));
            let t = ((self.elapsed - 110.) / 210.).clamp(0., 1.);
            self.amount = self.from * (1. - t * t * (3. - 2. * t));
        }
        delta - used
    }
    fn hidden(&self) -> bool {
        self.amount == 0. && self.target == 0.
    }
}
pub(super) struct MenuState {
    pub amount: f32,
    target: f32,
    from: f32,
    elapsed: f32,
    duration: f32,
    view: View,
    drawer: SurfaceMotion,
    sheet: SurfaceMotion,
    drawer_layer: Option<Layer>,
    sheet_layer: Option<Layer>,
    pub(super) palette: Palette,
    themes: HashMap<usize, Palette>,
    pub selection: usize,
    pub keyboard: bool,
    emphasis: [f32; 8],
    stationary_start: Option<(usize, usize)>,
    /// Save-page geometry held under the game while that page fades away. Moved out of
    /// `sheet_layer` for the transition; not a second framebuffer.
    reveal: Option<Reveal>,
    arm_reveal: bool,
    sheet_slide: PanelSlide,
    /// An open that already followed the finger starts the rest of the slide here.
    pub(super) seed_amount: Option<f32>,
    /// Shown-amount per millisecond at that release. Positive opens the panel.
    pub(super) seed_rate: f32,
}
struct Reveal {
    layer: Layer,
    elapsed: f32,
}
fn reveal_ms() -> f32 {
    super::motion::paced(280., 360.)
}
impl Default for MenuState {
    fn default() -> Self {
        Self {
            amount: 0.,
            target: 0.,
            from: 0.,
            elapsed: 0.,
            duration: 0.,
            view: View::Title,
            drawer: SurfaceMotion::default(),
            sheet: SurfaceMotion::default(),
            drawer_layer: None,
            sheet_layer: None,
            palette: Palette::from_rgb(std::iter::once([235, 242, 248])),
            themes: HashMap::new(),
            selection: 0,
            keyboard: false,
            emphasis: [1., 0., 0., 0., 0., 0., 0., 0.],
            stationary_start: None,
            reveal: None,
            arm_reveal: false,
            sheet_slide: PanelSlide::Soft,
            seed_amount: None,
            seed_rate: 0.,
        }
    }
}
impl MenuState {
    pub(super) fn hold_surface(&mut self, pause: bool, shown: f32) {
        let shown = shown.clamp(0., 1.);
        let motion = if pause {
            &mut self.drawer
        } else {
            &mut self.sheet
        };
        motion.amount = shown;
        motion.from = shown;
        motion.target = shown;
        motion.scale = 1.;
        motion.from_scale = 1.;
        // Keep the row stagger in step with the finger-held amount.
        motion.elapsed = shown * super::motion::page::enter_ms();
    }
    /// Aim the surface at `goal` from wherever the finger released it.
    /// `rate` is the shown-amount per millisecond at release (positive opens).
    pub(super) fn release_surface(&mut self, pause: bool, goal: f32, rate: f32) {
        let motion = if pause {
            &mut self.drawer
        } else {
            &mut self.sheet
        };
        motion.from = motion.amount;
        motion.target = goal.clamp(0., 1.);
        motion.elapsed = 0.;
        motion.from_scale = motion.scale;
        motion.coast = super::motion::settle_ms(
            super::motion::surface_ms(motion.target > 0., pause),
            motion.from,
            motion.target,
            rate,
        );
    }
    pub fn needs_sync(&self, view: View) -> bool {
        self.view != view
    }
    pub fn closing(&self) -> bool {
        self.target == 0. && self.amount > 0.
    }
    pub fn change(&mut self, view: View, animate: bool) {
        let target = if is_menu(view) { 1. } else { 0. };
        let fresh_pause = view == View::Pause && self.target == 0. && self.amount == 0.;
        self.view = view;
        self.drawer.change(view == View::Pause, animate, true);
        self.sheet
            .change(is_menu(view) && view != View::Pause, animate, false);
        // The title and the extras index are drawn in the shared frame, so a menu that was
        // open over them can finish closing. The other full-screen pages paint themselves and
        // would never show that departure; drop it instead of leaving a stuck layer.
        let departing = !self.drawer.hidden() || !self.sheet.hidden();
        let keeps_departure = animate && departing && matches!(view, View::Title | View::Extras);
        if !keeps_departure
            && matches!(
                view,
                View::Title
                    | View::Extras
                    | View::MusicRoom
                    | View::CgGallery
                    | View::Achievements
                    | View::Timeline
            )
        {
            self.amount = 0.;
            self.target = 0.;
            self.drawer = SurfaceMotion::default();
            self.sheet = SurfaceMotion::default();
            self.drawer_layer = None;
            self.sheet_layer = None;
            return;
        }
        if target != self.target {
            self.from = self.amount;
            self.target = target;
            self.elapsed = 0.;
            self.duration = super::motion::menu_fade_ms(target > 0.);
        }
        if !animate {
            self.amount = target;
        }
        if fresh_pause {
            self.selection = 0;
            self.keyboard = false;
            self.emphasis = [1., 0., 0., 0., 0., 0., 0., 0.];
        }
        self.finish_slide(view);
    }
    fn finish_slide(&mut self, view: View) {
        if !cfg!(target_os = "horizon") {
            self.seed_amount = None;
            return;
        }
        if is_menu(view) && view != View::Pause {
            self.sheet_slide = match view {
                View::History => PanelSlide::FromTop,
                View::Settings | View::Fonts | View::Save | View::Load => PanelSlide::FromRight,
                _ => PanelSlide::Soft,
            };
        }
        if self.sheet_slide == PanelSlide::FromRight
            && matches!(view, View::Settings | View::Fonts | View::Save | View::Load)
        {
            // Redrawn as the push underlay. Leaving the drawer to slide on its own
            // smears every pause button across the corridor.
            self.drawer.amount = 0.;
            self.drawer.target = 0.;
            self.drawer.scale = 1.;
            self.drawer.from_scale = 1.;
            self.drawer_layer = None;
        }
        if view == View::Pause
            && self.sheet_slide == PanelSlide::FromRight
            && self.sheet.amount > 0.
        {
            self.drawer.amount = 1.;
            self.drawer.target = 1.;
            self.drawer.scale = 1.;
            self.drawer.from_scale = 1.;
            self.drawer.elapsed = 0.;
        }
        if let Some(shown) = self.seed_amount.take() {
            let shown = shown.clamp(0., 1.);
            let rate = self.seed_rate;
            self.seed_rate = 0.;
            let coast = super::motion::settle_ms(
                super::motion::surface_ms(true, view == View::Pause),
                shown,
                1.,
                rate,
            );
            if view == View::Pause {
                self.drawer.amount = shown;
                self.drawer.from = shown;
                self.drawer.scale = 1.;
                self.drawer.from_scale = 1.;
                self.drawer.elapsed = 0.;
                self.drawer.coast = coast;
            } else if is_menu(view) && view != View::Pause {
                self.sheet.amount = shown;
                self.sheet.from = shown;
                self.sheet.scale = 1.;
                self.sheet.from_scale = 1.;
                self.sheet.elapsed = 0.;
                self.sheet.coast = coast;
            }
        }
    }
    /// The next view change away from the archive should reveal the game under the page
    /// that is already on screen, instead of fading that page's text back over the game.
    pub fn arm_archive_reveal(&mut self) {
        self.arm_reveal = true;
    }
    pub fn take_archive_reveal(&mut self) -> bool {
        std::mem::take(&mut self.arm_reveal)
    }
    pub fn reveal_active(&self) -> bool {
        self.reveal.is_some()
    }
    /// How opaque the prepared game should be (0 = the save page still covers it).
    pub fn reveal_alpha(&self) -> Option<f32> {
        let reveal = self.reveal.as_ref()?;
        let t = (reveal.elapsed / reveal_ms()).clamp(0., 1.);
        Some(t * t * (3. - 2. * t))
    }
    /// Advance the reveal by real milliseconds. True on the frame it finishes.
    pub fn tick_reveal(&mut self, delta: f32) -> bool {
        let Some(reveal) = self.reveal.as_mut() else {
            return false;
        };
        reveal.elapsed += delta;
        if reveal.elapsed >= reveal_ms() {
            self.reveal = None;
            true
        } else {
            false
        }
    }
    pub fn paint_reveal_under(&self, f: &mut Frame) {
        if let Some(reveal) = &self.reveal {
            reveal.layer.paint_under(f);
        }
    }
    fn select(&mut self, index: usize) -> bool {
        if self.selection == index {
            return false;
        }
        self.selection = index;
        true
    }
    pub fn tick(&mut self, delta: u64, animate: bool) -> bool {
        let closing = self.closing();
        // Complete the departure before revealing the destination. On reversal,
        // the visible surface keeps its current position and scale.
        if self.view == View::Pause {
            let remaining = self.sheet.tick(delta as f32, animate, false);
            if self.sheet.hidden() {
                self.drawer.tick(remaining, animate, true);
            }
        } else if is_menu(self.view) {
            let remaining = self.drawer.tick(delta as f32, animate, true);
            if self.drawer.hidden() {
                self.sheet.tick(remaining, animate, false);
            }
        } else {
            self.drawer.tick(delta as f32, animate, true);
            self.sheet.tick(delta as f32, animate, false);
        }
        if self.drawer.hidden() {
            self.drawer_layer = None;
        }
        if self.sheet.hidden() {
            self.sheet_layer = None;
        }
        // Focus travel is the shared page language (wash + label shift), driven
        // by the same blend on every page; `animate == false` snaps.
        for (index, emphasis) in self.emphasis.iter_mut().enumerate() {
            let target = if index == self.selection { 1. } else { 0. };
            *emphasis = super::motion::focus_blend(*emphasis, target, delta as f32, animate);
        }
        if !animate {
            self.amount = self.target;
        } else if self.amount != self.target {
            self.elapsed += delta as f32;
            let t = (self.elapsed / self.duration.max(1.)).min(1.);
            let ease = if super::motion::console_motion() {
                super::motion::ease_in_out(t)
            } else if self.target > self.from {
                1. - (1. - t).powi(3)
            } else {
                t * t * (3. - 2. * t)
            };
            self.amount = self.from + (self.target - self.from) * ease;
        }
        closing && !self.closing()
    }
    pub fn offset(&self, pause: bool) -> (f32, f32) {
        // The pause paper rises from the bottom edge everywhere. On Switch this
        // is also the finger-follow mapping (`hold_surface` writes the shown
        // amount, this turns it back into pixels), so it must stay 720-based.
        if pause {
            return (0., 720. * (1. - self.drawer.amount));
        }
        if cfg!(target_os = "horizon") {
            let t = self.sheet.amount;
            return match self.sheet_slide {
                PanelSlide::FromTop => (0., (t - 1.) * 720.),
                PanelSlide::FromRight => ((1. - t) * 1280., 0.),
                // Confirm sheets keep the scale-and-fade and no longer slide sideways.
                PanelSlide::Soft => {
                    if matches!(self.view, View::TitleConfirm | View::QuitConfirm) {
                        (0., 0.)
                    } else {
                        (24. * (1. - t), 0.)
                    }
                }
            };
        }
        let dx = if matches!(self.view, View::TitleConfirm | View::QuitConfirm) {
            0.
        } else {
            24. * (1. - self.sheet.amount)
        };
        (dx, 0.)
    }
    fn rigid(&self, pause: bool) -> bool {
        // The pause paper only translates (rise + fade); it never scales, on
        // either platform. Sheets keep their existing treatment.
        pause || (cfg!(target_os = "horizon") && self.sheet_slide != PanelSlide::Soft)
    }
    fn transform(&self, pause: bool) -> SurfaceTransform {
        let motion = if pause { &self.drawer } else { &self.sheet };
        let [x, y, w, h] = if pause { PANEL } else { SHEET };
        let (dx, dy) = self.offset(pause);
        SurfaceTransform {
            center: [x + w * 0.5, y + h * 0.5],
            dx,
            dy,
            scale: if self.rigid(pause) { 1. } else { motion.scale },
        }
    }
    pub fn local_point(&self, pause: bool, point: (f32, f32)) -> (f32, f32) {
        self.transform(pause).inverse_point(point)
    }
    pub fn local_rect(&self, pause: bool, rect: Rect) -> Rect {
        let transform = self.transform(pause);
        let (x, y) = transform.inverse_point((rect[0], rect[1]));
        [x, y, rect[2] / transform.scale, rect[3] / transform.scale]
    }
    pub fn pointer_ready(&self) -> bool {
        !is_menu(self.view)
            || if self.view == View::Pause {
                self.sheet.hidden()
            } else {
                self.drawer.hidden()
            }
    }
    fn palette(&mut self, texture: usize, bytes: Option<&[u8]>, fallback: [u8; 3]) -> Palette {
        if let Some(bytes) = bytes {
            *self.themes.entry(texture).or_insert_with(|| {
                image::load_from_memory(bytes)
                    .map(|im| {
                        Palette::from_rgb(
                            im.resize_exact(64, 36, image::imageops::FilterType::Triangle)
                                .to_rgb8()
                                .pixels()
                                .map(|p| p.0),
                        )
                    })
                    .unwrap_or_else(|_| Palette::from_rgb(std::iter::once(fallback)))
            })
        } else {
            Palette::from_rgb(std::iter::once(fallback))
        }
    }
}

fn source(ui: &Ui) -> (usize, Option<&'static [u8]>, [f32; 2], [u8; 3]) {
    if ui.title_background() {
        let art = ui.title_art();
        return (
            art.texture,
            art.bytes.map(clannad_remake::asset_data::resolve),
            art.size,
            [230, 240, 235],
        );
    }
    let resource = ui
        .director
        .state
        .transition
        .as_ref()
        .filter(|t| t.progress(ui.director.now_ms) < 0.5)
        .map_or(ui.director.state.resource.as_str(), |t| t.from.as_str());
    if let Some(art) = clannad_remake::assets::art(resource) {
        return (
            art.texture,
            art.bytes.map(clannad_remake::asset_data::resolve),
            art.size,
            [128, 128, 128],
        );
    }
    if resource == "AKA" {
        return (0, None, [1280., 720.], [255, 0, 0]);
    }
    let scene = resource_scene(resource);
    let bytes: Option<&'static [u8]> = match scene {
        Scene::Hill => Some(include_bytes!("../../assets/art/hill.png")),
        Scene::Snow => Some(include_bytes!("../../assets/art/opening-v3/snow.png")),
        Scene::Road => Some(include_bytes!("../../assets/art/opening-v3/road.png")),
        Scene::Gate => Some(include_bytes!("../../assets/art/opening-v3/gate.png")),
        Scene::Sky => Some(include_bytes!("../../assets/art/opening-v3/sky.png")),
        Scene::NagisaA => Some(include_bytes!("../../assets/art/opening-v3/nagisa-a.png")),
        Scene::NagisaB => Some(include_bytes!("../../assets/art/opening-v3/nagisa-b.png")),
        Scene::NagisaC => Some(include_bytes!("../../assets/art/opening-v3/nagisa-c.png")),
        Scene::NagisaD => Some(include_bytes!("../../assets/art/opening-v3/nagisa-d.png")),
        Scene::NagisaE => Some(include_bytes!("../../assets/art/opening-v4/nagisa-e.png")),
        Scene::Uphill => Some(include_bytes!("../../assets/art/opening-v4/uphill.png")),
        _ => None,
    };
    (
        crate::render::scene_texture(scene),
        bytes,
        [1280., 720.],
        if scene == Scene::White {
            [255; 3]
        } else {
            [0; 3]
        },
    )
}
fn cover(size: [f32; 2], rect: Rect) -> Rect {
    let scale = (rect[2] / size[0]).max(rect[3] / size[1]);
    let w = rect[2] / (size[0] * scale);
    let h = rect[3] / (size[1] * scale);
    [(1. - w) * 0.5, (1. - h) * 0.5, w, h]
}
fn rounded(f: &mut Frame, rect: Rect, tint: [f32; 4], border: f32) {
    f.rect(rect, tint);
    f.quads.last_mut().unwrap().rounding = [30., border];
}
impl Ui {
    pub(super) fn menu_control(&self, selected: bool) -> [f32; 4] {
        if matches!(self.view, View::Settings | View::Fonts) {
            return super::settings_design::control(selected);
        }
        if self.menu.palette.dark {
            [0.025, 0.055, 0.08, if selected { 0.92 } else { 0.55 }]
        } else {
            [0.58, 0.70, 0.80, if selected { 0.28 } else { 0.12 }]
        }
    }
    pub(super) fn menu_accent(&self, alpha: f32) -> [f32; 4] {
        if matches!(self.view, View::Settings | View::Fonts) {
            return super::settings_design::color([11, 101, 83], alpha);
        }
        self.menu.palette.line(alpha)
    }
    pub(super) fn menu_scene_is_dark(&mut self) -> bool {
        let (texture, bytes, _, fallback) = source(self);
        self.menu.palette(texture, bytes, fallback).dark
    }
    /// History slides down from the top and the pause sheet rises from the bottom.
    /// The reading screen moves the other way. Settings, save/load and the collection
    /// stay on the horizontal push (`PanelSlide::FromRight`).
    fn vertical_scene_dy(&self) -> f32 {
        if !cfg!(target_os = "horizon") {
            return 0.;
        }
        if self.menu.sheet_slide == PanelSlide::FromRight && !self.menu.sheet.hidden() {
            return 0.;
        }
        if !self.menu.drawer.hidden() && self.menu.sheet.hidden() && self.menu.drawer.amount < 0.999
        {
            return super::history::gesture::scene_push_dy(
                super::history::gesture::FollowEdge::Bottom,
                self.menu.drawer.amount,
            );
        }
        if self.menu.sheet_slide == PanelSlide::FromTop
            && !self.menu.sheet.hidden()
            && self.menu.sheet.amount < 0.999
        {
            return super::history::gesture::scene_push_dy(
                super::history::gesture::FollowEdge::Top,
                self.menu.sheet.amount,
            );
        }
        0.
    }
    pub(super) fn wants_pause_push_underlay(&self) -> bool {
        cfg!(target_os = "horizon")
            && self.menu.sheet_slide == PanelSlide::FromRight
            && self.menu.sheet.amount < 0.999
            && matches!(
                self.view,
                View::Settings | View::Fonts | View::Save | View::Load
            )
            && self.navigation.last().copied() == Some(View::Pause)
    }
    pub(super) fn menu_view_changed(&mut self) {
        if matches!(self.view, View::TitleConfirm | View::QuitConfirm) {
            self.menu.stationary_start = None;
            self.open_navigation_confirmation();
        } else if matches!(self.view, View::Pause | View::Settings | View::Fonts) {
            self.arm_sheet_portrait();
        } else {
            self.clear_sheet_portrait();
        }
        if self.view == View::Credits {
            self.credits = super::credits::State::default();
        }
        if matches!(self.view, View::History | View::Credits) {
            self.menu.stationary_start = None;
        }
        if matches!(self.view, View::Save | View::Load) {
            self.open_archive();
        }
        if self.menu.take_archive_reveal() {
            // The slot zoom already showed the destination. Snap the menu away so the
            // save page is not painted back over the game, and so the dialogue and the
            // bottom bar are on this frame.
            self.menu.drawer_layer = None;
            self.menu.sheet_layer = None;
            self.menu.reveal = None;
            self.menu.change(self.view, false);
            self.load_note = false;
            return;
        }
        let snap = self.archive.take_snap_open();
        self.menu
            .change(self.view, !self.settings.no_window_animation && !snap);
        if let Some(slot) = self.archive.take_pending_zoom() {
            self.archive_load(slot);
        }
        if self.menu.closing() {
            self.audio.pause_scene_audio();
        }
    }
    pub(super) fn menu_scene_art(&self) -> (usize, Rect) {
        let (texture, _, size, _) = source(self);
        (texture, cover(size, [0., 0., 1280., 720.]))
    }

    pub(super) fn menu_surface(&mut self, f: &mut Frame, rect: Rect) {
        self.menu.stationary_start = None;
        if matches!(self.view, View::Settings | View::Fonts) {
            self.settings_surface(f, rect);
            return;
        }
        let (texture, bytes, size, fallback) = source(self);
        let palette = self.menu.palette(texture, bytes, fallback);
        self.menu.palette = palette;
        rounded(
            f,
            [rect[0] + 2., rect[1] + 8., rect[2], rect[3]],
            [0.02, 0.06, 0.10, 0.12],
            0.,
        );
        if bytes.is_some() {
            f.image(rect, texture, 1.);
            let q = f.quads.last_mut().unwrap();
            q.uv = cover(size, rect);
            q.rounding = [30., 0.];
        } else {
            rounded(
                f,
                rect,
                [
                    fallback[0] as f32 / 255.,
                    fallback[1] as f32 / 255.,
                    fallback[2] as f32 / 255.,
                    1.,
                ],
                0.,
            );
        }
        let pause = self.view == View::Pause;
        let (a, b) = match (palette.dark, pause) {
            (true, true) => (0.50, 0.20),
            (false, true) => (0.78, 0.48),
            (true, false) => (0.85, 0.74),
            (false, false) => (0.90, 0.80),
        };
        // Keep the artwork/veil balance fixed throughout the transition. Both
        // belong to one surface, so only its final opacity should be animated.
        let background = f.quads.last_mut().unwrap();
        background.overlay_tint = palette.tint(a);
        background.bottom_overlay_tint = palette.tint(b);
        rounded(f, rect, palette.line(0.72), 1.2);
        rounded(
            f,
            [rect[0] + 1.5, rect[1] + 1.5, rect[2] - 3., rect[3] - 3.],
            [0.89, 0.96, 1., if palette.dark { 0.12 } else { 0.35 }],
            0.7,
        );
    }
    /// The pause menu: one centred ivory paper, identical on desktop and Switch.
    ///
    /// Composition (top to bottom): page header with the date/chapter at its
    /// right, eight single-column rows separated by hairlines, then a footer
    /// rule with the input hint and the wordmark. Focus is the shared wash +
    /// accent bar + label shift; rows stagger in from the surface clock's
    /// shown amount, so a finger-followed open and a keyed open share one
    /// motion. Everything is a flat quad or a text run — no glow, blur or
    /// translucent stacks — for the Tegra X1.
    pub(super) fn pause_menu(&mut self, f: &mut Frame) {
        use super::design;
        self.menu.stationary_start = None;
        // Backdrop first: buttons resolve in reverse, so rows and the close
        // cross win inside the paper and a tap outside closes.
        self.buttons.push(Button {
            rect: self
                .menu
                .local_rect(true, [0., 0., crate::render::W, crate::render::H]),
            action: Action::Back,
        });
        // One flat dim over the scene. Fixed in the layer, so it fades in
        // place while the paper rises; in the finger-follow preview it is
        // translated with the sheet, which reads as the sheet's own shade.
        f.rect([0., 0., 1280., 720.], design::tint([18, 28, 32], 0.28));
        f.quads.last_mut().unwrap().fixed_in_menu = true;
        design::paper(f, PANEL, 1.);
        // Inner letter frame, as on the full-screen pages.
        design::rounded(
            f,
            [PANEL[0] + 18., PANEL[1] + 16., PANEL[2] - 36., PANEL[3] - 32.],
            design::tint(design::RULE, 0.55),
            14.,
            1.,
        );
        let content_x = PANEL[0] + PANEL_PAD;
        let content_w = PANEL[2] - PANEL_PAD * 2.;
        let header_y = PANEL[1] + 20.;
        let rows_top = design::page_header(
            f,
            "pause",
            "暂停片刻",
            "PAUSE",
            content_x,
            header_y,
            content_w,
            1.,
        );
        debug_assert_eq!(rows_top, ROWS[0]);
        // Date and chapter, formerly corner metadata over glow veils, now set
        // in the paper at the header's right, level with the caption.
        let (date, chapter) = self.director.state.date.split_once('·').map_or(
            (self.director.state.date.as_str(), ""),
            |(date, chapter)| (date.trim(), chapter.trim()),
        );
        let when = match (date.is_empty(), chapter.is_empty()) {
            (true, true) => String::new(),
            (false, true) => date.to_string(),
            (true, false) => chapter.to_string(),
            (false, false) => format!("{date} · {chapter}"),
        };
        if !when.is_empty() {
            f.styled_text(
                "pause_scene_date",
                when,
                [content_x + content_w - 320., header_y + 44., 320., 26.],
                design::CAPTION_SIZE,
                design::MUTED,
                TextStyle {
                    right_aligned: true,
                    tracking: 1.5,
                    ..Default::default()
                },
            );
            f.text.last_mut().unwrap().set_fixed_font(design::SERIF);
        }
        // Back arrow, top-right of the paper, as on the archive page. The
        // 48px hit rect is already a comfortable finger target.
        let close = [content_x + content_w - 48., PANEL[1] + 8., 48., 48.];
        f.styled_text(
            "pause_back",
            "←",
            [close[0], close[1] + 8., close[2], 34.],
            24.,
            design::INK,
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );
        self.buttons.push(Button {
            rect: close,
            action: Action::Back,
        });
        // Row stagger derives from the surface clock, never a second clock.
        // When this is drawn as an underlay/preview (push under settings, or
        // the finger-follow sheet over Play) the drawer amount is not the
        // shown progress, so the list is drawn settled and the caller's
        // translation carries it. The 1.2 headroom lets rows settle just
        // before the paper does, and keeps a close-drag from erasing the
        // list while the paper is still mostly on screen. With
        // no_window_animation the amount snaps to 1, so rows snap too.
        // Row stagger runs on the shared page clock: real elapsed time since
        // the surface started opening, eased per row by `motion::stagger`
        // (ease_in_out). A settled or underlay draw shows every row.
        let span = super::motion::page::row_ms()
            + (PAUSE_LABELS.len() - 1) as f32 * super::motion::page::STAGGER_MS;
        let elapsed = if self.view == View::Pause && self.menu.drawer.amount < 1. {
            self.menu.drawer.elapsed
        } else {
            span
        };
        for (i, label) in PAUSE_LABELS.into_iter().enumerate() {
            let row = pause_row_rect(i);
            let progress = super::motion::stagger(elapsed, i);
            let rise = (1. - progress) * super::motion::page::RISE_PX;
            let drawn = [row[0], row[1] + rise, row[2], row[3]];
            let emphasis = self.menu.emphasis[i].clamp(0., 1.);
            let drawn_at = (f.quads.len(), f.text.len());
            design::focus_wash(f, drawn, emphasis, progress);
            if i + 1 < PAUSE_LABELS.len() {
                design::rule(
                    f,
                    content_x + 20.,
                    drawn[1] + design::ROW_H - 1.,
                    content_w - 40.,
                    progress * 0.85,
                );
            }
            let rgb = design::mix(
                [design::MUTED[0], design::MUTED[1], design::MUTED[2]],
                design::ACCENT,
                emphasis,
            );
            f.styled_text(
                format!("pause{i}"),
                label,
                [
                    content_x + 20. + super::motion::page::FOCUS_SHIFT_PX * emphasis,
                    drawn[1] + 10.,
                    340.,
                    36.,
                ],
                design::LABEL_SIZE,
                [rgb[0], rgb[1], rgb[2], (255. * progress) as u8],
                TextStyle {
                    weight: Weight::MEDIUM,
                    tracking: 1.,
                    ..Default::default()
                },
            );
            design::caption(
                f,
                &format!("pause_num{i}"),
                &format!("{:02}", i + 1),
                [content_x + content_w - 56., drawn[1] + 17., 40., 24.],
                progress * (0.55 + 0.45 * emphasis),
            );
            f.text.last_mut().unwrap().style.right_aligned = true;
            let action = pause_action(i);
            self.buttons.push(Button {
                rect: row,
                action: action.clone(),
            });
            // Touch press shrink, as the old Switch tiles had; a no-op for mouse.
            let scale = self.touch_press_scale(&action, row[2]);
            super::touch::shrink_drawn(
                f,
                drawn_at,
                [row[0] + row[2] * 0.5, row[1] + row[3] * 0.5],
                scale,
            );
        }
        let footer_y = ROWS[ROWS.len() - 1] + design::ROW_H + 16.;
        design::rule(f, content_x, footer_y, content_w, 1.);
        f.styled_text(
            "pause_hint",
            "↑↓ 移动 · Enter / A 确认 · Esc / B 返回",
            [content_x, footer_y + 12., 360., 28.],
            design::CAPTION_SIZE,
            design::MUTED,
            TextStyle {
                tracking: 1.5,
                ..Default::default()
            },
        );
        f.text.last_mut().unwrap().set_fixed_font(design::SERIF);
        f.image(
            [content_x + content_w - 132., footer_y + 10., 132., 30.],
            crate::render::TITLE_WORDMARK_TEXTURE,
            0.75,
        );
    }

    pub(super) fn pause_pointer_moved(&mut self, pointer: (f32, f32)) {
        if self.view != View::Pause || !self.menu.pointer_ready() {
            return;
        }
        let local = self.menu.local_point(true, pointer);
        if let Some(index) = (0..PAUSE_LABELS.len())
            .find(|&index| contains(pause_row_rect(index), local))
        {
            if self.menu.select(index) {
                self.audio.play_menu_hover();
            }
        }
    }
}

impl Ui {
    pub(super) fn pause_key(&mut self, key: &Key) -> Option<Signal> {
        if self.view != View::Pause {
            return None;
        }
        match key {
            Key::Named(
                NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::Tab,
            ) => {
                self.menu.keyboard = true;
                // One column everywhere: Down/Right/Tab advance, Up/Left go
                // back, wrapping at both ends (gamepad d-pad arrives as
                // arrow keys, so all four directions stay useful).
                let count = PAUSE_LABELS.len();
                let back = matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft));
                let index = (self.menu.selection + if back { count - 1 } else { 1 }) % count;
                if self.menu.select(index) {
                    self.audio.play_menu_hover();
                }
                Some(Signal::None)
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                Some(self.perform(pause_action(self.menu.selection)))
            }
            _ => None,
        }
    }
    pub(super) fn menu_finish_frame(&mut self, f: &mut Frame, start: (usize, usize)) {
        let active = is_menu(self.view);
        if active {
            let p = self.menu.palette;
            let overlay = f.overlay_start.map(|(q, t)| (q - start.0, t - start.1));
            let overlay_text = f.overlay_start.map(|(_, t)| t).unwrap_or(usize::MAX);
            for (index, text) in f.text[start.1..].iter_mut().enumerate() {
                if matches!(
                    self.view,
                    // The pause paper is opaque ivory with its own ink, muted
                    // and accent; the scene palette must not repaint it.
                    View::Pause
                        | View::Save
                        | View::Load
                        | View::Continue
                        | View::Credits
                        | View::History
                        | View::TitleConfirm
                        | View::QuitConfirm
                ) || text.id.starts_with("confirm_")
                    || (self.panel.reset.is_some() && start.1 + index >= overlay_text)
                {
                    // The archive and confirmation panels supply their own colors.
                    continue;
                }
                // Preserve language/font-setting samples and their user controls.
                if text.id.contains("preview") || text.id.contains("sample") {
                    continue;
                }
                if text.font != FontTarget::Ui {
                    if text.id.starts_with("slot_") {
                        let alpha = text.color[3];
                        text.color = p.ink;
                        text.color[3] = alpha;
                    }
                    continue;
                }
                if matches!(self.view, View::Settings | View::Fonts) {
                    let [r, g, b, alpha] = text.color;
                    let rgb = match [r, g, b] {
                        [35, 51, 57] => super::settings_design::INK,
                        [95, 109, 108] => super::settings_design::MUTED,
                        [151, 65, 84] => super::settings_design::ACCENT,
                        _ => text.color,
                    };
                    text.color = [rgb[0], rgb[1], rgb[2], alpha];
                    continue;
                }
                if start.1 + index < overlay_text && !text.id.starts_with("calendar_thumbnail") {
                    let alpha = text.color[3];
                    text.color = p.ink;
                    text.color[3] = alpha;
                }
                text.style.outline = None;
                // UI preferences resolve face, custom colors and optional decoration.
                // With no custom color, the scene-derived ink remains the default.
                text.style.shadow = None;
                text.style.weight = Weight::SEMIBOLD;
            }
            let layer = Layer {
                quads: f.quads.split_off(start.0),
                text: f.text.split_off(start.1),
                overlay,
                pause: self.view == View::Pause,
                stationary: self
                    .menu
                    .stationary_start
                    .map(|(q, t)| (q - start.0, t - start.1)),
            };
            f.overlay_start = None;
            if layer.pause {
                self.menu.drawer_layer = Some(layer);
            } else {
                self.menu.sheet_layer = Some(layer);
            }
        } else if !self.menu.closing() {
            return;
        }
        // The destination waits for the outgoing surface to finish. Keep the
        // same stacking while either clock is being reversed.
        let mut painted = false;
        let push_dy = self.vertical_scene_dy();
        if self.panel_is_closing()
            || push_dy.abs() > 0.5
            || (cfg!(target_os = "horizon")
                && self.menu.sheet_slide == PanelSlide::FromRight
                && !self.menu.sheet.hidden())
        {
            // The page that follows the finger sits above the sharp scene.
            // A vertical push uses the same split: everything drawn so far is the
            // page that is leaving.
            f.menu_underlay_end = Some((f.quads.len(), f.text.len()));
        }
        for (layer, motion, current) in [
            (
                &self.menu.drawer_layer,
                &self.menu.drawer,
                self.view == View::Pause,
            ),
            (
                &self.menu.sheet_layer,
                &self.menu.sheet,
                active && self.view != View::Pause,
            ),
        ] {
            if let Some(layer) = layer.as_ref().filter(|_| !motion.hidden()) {
                if painted {
                    f.menu_underlay_end = Some((f.quads.len(), f.text.len()));
                }
                // Rigid only means "never scales": the pause paper still
                // fades with its clock (rise + fade). Horizon sheets keep
                // full opacity while they follow the finger.
                let opacity = if !layer.pause && self.menu.rigid(layer.pause) {
                    1.
                } else {
                    motion.amount
                };
                layer.paint(f, opacity, self.menu.transform(layer.pause), !current);
                painted = true;
            }
        }
        self.shift_closing_follow(f);
        if cfg!(target_os = "horizon") && self.menu.sheet_slide == PanelSlide::FromRight {
            let t = self.menu.sheet.amount;
            if t < 0.999
                && let Some((quads, text)) = f.menu_underlay_end
            {
                let dx = -t * 1280.;
                for quad in &mut f.quads[..quads] {
                    quad.rect[0] += dx;
                    quad.pivot[0] += dx;
                }
                for item in &mut f.text[..text] {
                    item.rect[0] += dx;
                    if let Some(clip) = item.clip.as_mut() {
                        clip[0] += dx;
                    }
                }
            }
        }
        if push_dy.abs() > 0.5
            && let Some((quads, text)) = f.menu_underlay_end
        {
            for quad in &mut f.quads[..quads] {
                quad.rect[1] += push_dy;
                quad.pivot[1] += push_dy;
            }
            for item in &mut f.text[..text] {
                item.rect[1] += push_dy;
                if let Some(clip) = item.clip.as_mut() {
                    clip[1] += push_dy;
                }
            }
        }
        let transform = self.menu.transform(self.view == View::Pause);
        for b in &mut self.buttons {
            b.rect = transform.rect(b.rect);
        }
        for s in &mut self.panel.sliders {
            s.rect = transform.rect(s.rect);
        }
        if let Some(dragging) = &mut self.panel.dragging {
            if let Some(slider) = self
                .panel
                .sliders
                .iter()
                .find(|s| s.target == dragging.target)
            {
                dragging.rect = slider.rect;
            }
        }
        if cfg!(target_os = "horizon")
            && self.view == View::Pause
            && self.menu.sheet_slide == PanelSlide::FromRight
        {
            let t = self.menu.sheet.amount;
            if t < 0.999 {
                let dx = -t * 1280.;
                for button in &mut self.buttons {
                    button.rect[0] += dx;
                }
            }
        }
        if !active {
            self.buttons.clear();
            self.panel.sliders.clear();
        }
    }
}
impl Layer {
    /// Draw this surface as its own layer, before whatever the caller adds next.
    /// Ignores the overlay split: text stays with these quads, under the game.
    fn paint_under(&self, f: &mut Frame) {
        f.quads.extend(self.quads.iter().cloned());
        for original in &self.text {
            let mut text = original.clone();
            text.id = format!("archive_under:{}", text.id);
            f.text.push(text);
        }
    }
    fn paint(&self, f: &mut Frame, amount: f32, transform: SurfaceTransform, outgoing: bool) {
        let start = (f.quads.len(), f.text.len());
        if let Some((q, t)) = self.overlay {
            f.overlay_start = Some((start.0 + q, start.1 + t));
        }
        let stationary = self.stationary.unwrap_or((usize::MAX, usize::MAX));
        let alpha = if self.pause {
            0.65 + 0.35 * amount
        } else {
            amount
        };
        for (index, original) in self.quads.iter().enumerate() {
            let mut q = original.clone();
            let fixed = original.fixed_in_menu || index >= stationary.0;
            let opacity = if fixed { amount } else { alpha };
            if !fixed {
                q.rect = transform.rect(q.rect);
                q.pivot = transform.point(q.pivot);
                q.rounding = q.rounding.map(|value| value * transform.scale);
            }
            q.tint[3] *= opacity;
            q.bottom_tint[3] *= opacity;
            f.quads.push(q);
        }
        for (index, original) in self.text.iter().enumerate() {
            let mut t = original.clone();
            let fixed = index >= stationary.1;
            let opacity = if fixed { amount } else { alpha };
            if !fixed {
                let [x, y] = transform.point([t.rect[0], t.rect[1]]);
                t.rect[0] = x;
                t.rect[1] = y;
                t.presentation_scale *= transform.scale;
                t.clip = t.clip.map(|rect| transform.rect(rect));
            }
            t.color[3] = (t.color[3] as f32 * opacity) as u8;
            if let Some((color, _)) = &mut t.style.shadow {
                color[3] = (color[3] as f32 * opacity) as u8;
            }
            if let Some((color, _)) = &mut t.style.outline {
                color[3] = (color[3] as f32 * opacity) as u8;
            }
            if outgoing {
                t.id = format!(
                    "menu_outgoing_{}:{}",
                    if self.pause { "drawer" } else { "sheet" },
                    t.id
                );
            }
            f.text.push(t);
        }
    }
}

/// The eight pause actions, in row order. This is the union of the old
/// desktop drawer and Switch grid; quick save/load use slot 0 as before.
fn pause_action(index: usize) -> Action {
    match index {
        0 => Action::Back,
        1 => Action::Open(View::Save),
        2 => Action::Open(View::Load),
        3 => Action::Open(View::History),
        4 => Action::Open(View::Settings),
        5 => Action::Save(0),
        6 => Action::Load(0),
        _ => Action::Open(View::TitleConfirm),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn linear_to_u8(channel: f32) -> u8 {
        let c = channel.clamp(0., 1.);
        let encoded = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1. / 2.4) - 0.055
        };
        (encoded * 255.).round() as u8
    }

    fn write_sheet(path: &std::path::Path, frame: &Frame) {
        let mut image = image::RgbaImage::from_pixel(1280, 720, image::Rgba([12, 22, 28, 255]));
        for quad in &frame.quads {
            let [x, y, w, h] = quad.rect;
            if w < 1. || h < 1. || quad.tint[3] <= 0.01 {
                continue;
            }
            let color = if quad.texture != 0 && quad.rect[3] > 200. {
                [186, 196, 188, 70]
            } else if quad.texture != 0 && quad.tint[0] > 0.9 {
                [168, 186, 176, (quad.tint[3] * 255.).round() as u8]
            } else {
                [
                    linear_to_u8(quad.tint[0]),
                    linear_to_u8(quad.tint[1]),
                    linear_to_u8(quad.tint[2]),
                    (quad.tint[3].clamp(0., 1.) * 255.).round() as u8,
                ]
            };
            let x0 = x.max(0.) as u32;
            let y0 = y.max(0.) as u32;
            let x1 = (x + w).clamp(0., 1280.).ceil() as u32;
            let y1 = (y + h).clamp(0., 720.).ceil() as u32;
            for py in y0..y1.min(720) {
                for px in x0..x1.min(1280) {
                    let dst = image.get_pixel(px, py).0;
                    let a = color[3] as f32 / 255.;
                    let mix =
                        |i: usize| (color[i] as f32 * a + dst[i] as f32 * (1. - a)).round() as u8;
                    image.put_pixel(px, py, image::Rgba([mix(0), mix(1), mix(2), 255]));
                }
            }
        }
        image.save(path).unwrap();
    }

    #[test]
    fn pause_paper_rows_share_one_column_and_focus_language() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-paper");
        for selection in 0..8 {
            ui.menu.selection = selection;
            ui.menu.tick(500, false); // Focus emphasis snaps to the selection.
            ui.buttons.clear();
            let mut frame = Frame::default();
            ui.pause_menu(&mut frame);
            // Backdrop + close cross + eight rows.
            assert_eq!(ui.buttons.len(), 10);
            assert!(matches!(ui.buttons[0].action, Action::Back));
            assert!(matches!(ui.buttons[1].action, Action::Back));
            // One opaque ivory paper, centred.
            let paper = frame
                .quads
                .iter()
                .find(|quad| quad.rect == PANEL)
                .expect("pause paper");
            assert_eq!(
                &paper.tint[..3],
                &super::super::design::tint(super::super::design::PAPER, 1.)[..3]
            );
            assert_eq!(paper.tint[3], 1.);
            for (index, button) in ui.buttons[2..].iter().enumerate() {
                assert_eq!(button.rect, pause_row_rect(index));
                assert_eq!(button.rect[3], super::super::design::ROW_H);
                assert!(button.rect[0] >= PANEL[0]);
                assert!(button.rect[0] + button.rect[2] <= PANEL[0] + PANEL[2]);
                assert!(button.rect[1] >= PANEL[1]);
                assert!(button.rect[1] + button.rect[3] <= PANEL[1] + PANEL[3]);
                if index > 0 {
                    // Single column: same x/width, strictly below the row above.
                    assert_eq!(button.rect[0], ui.buttons[2].rect[0]);
                    assert_eq!(button.rect[2], ui.buttons[2].rect[2]);
                    assert!(button.rect[1] >= ui.buttons[1 + index].rect[1] + super::super::design::ROW_H);
                }
                let label = frame
                    .text
                    .iter()
                    .find(|text| text.id == format!("pause{index}"))
                    .unwrap();
                assert_eq!(label.value, PAUSE_LABELS[index]);
                assert!(label.size >= 22.);
                if index == selection {
                    let accent = super::super::design::ACCENT;
                    assert_eq!(label.color, [accent[0], accent[1], accent[2], 255]);
                    // Focused label shifts right by the shared amount.
                    assert_eq!(
                        label.rect[0],
                        PANEL[0] + PANEL_PAD + 20. + super::super::motion::page::FOCUS_SHIFT_PX
                    );
                } else {
                    assert_eq!(label.color, super::super::design::MUTED);
                    assert_eq!(label.rect[0], PANEL[0] + PANEL_PAD + 20.);
                }
            }
            // Row actions are the desktop/Switch union, in order.
            let actions: Vec<String> = ui.buttons[2..]
                .iter()
                .map(|button| format!("{:?}", button.action))
                .collect();
            assert_eq!(
                actions,
                [
                    "Back",
                    "Open(Save)",
                    "Open(Load)",
                    "Open(History)",
                    "Open(Settings)",
                    "Save(0)",
                    "Load(0)",
                    "Open(TitleConfirm)",
                ]
            );
            let hint = frame
                .text
                .iter()
                .find(|text| text.id == "pause_hint")
                .unwrap();
            assert!(hint.value.contains('A') && hint.value.contains('B'));
            assert!(hint.value.contains("Enter") && hint.value.contains("Esc"));
            assert!(hint.size >= 15.);
            assert!(
                frame
                    .text
                    .iter()
                    .all(|text| !text.id.contains("dialogue") && text.id != "pause_speaker"),
                "the story line is not drawn on the pause paper"
            );
            if selection == 0 {
                // No glow stacks, ornaments, lights or portrait: the only
                // textured quad is the footer wordmark.
                assert!(
                    frame.quads.iter().all(|quad| quad.shape == 0.),
                    "no glow quads on the pause paper"
                );
                assert!(frame.quads.iter().all(|quad| {
                    quad.texture == 0
                        || quad.texture == crate::render::TITLE_WORDMARK_TEXTURE
                }));
                assert!(frame.quads.len() < 40, "quad count stays restrained");
            }
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn pause_rows_stagger_from_surface_amount_and_snap_without_animation() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-stagger");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(60, true);
        let opening = ui.frame();
        let first = opening.text.iter().find(|t| t.id == "pause0").unwrap();
        let last = opening.text.iter().find(|t| t.id == "pause7").unwrap();
        assert!(first.color[3] > last.color[3], "rows stagger in order");
        // The last row is still risen below its resting label position
        // (plus the paper's own travel, which only adds downward offset).
        assert!(last.rect[1] > ROWS[7] + 10.);
        ui.settings.no_window_animation = true;
        ui.perform(Action::Back);
        ui.perform(Action::Open(View::Pause));
        let settled = ui.frame();
        for index in 0..8 {
            let label = settled
                .text
                .iter()
                .find(|t| t.id == format!("pause{index}"))
                .unwrap();
            assert_eq!(label.color[3], 255, "no-window-animation snaps row {index}");
            assert_eq!(label.rect[1], ROWS[index] + 10.);
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn sheet_pictures_show_the_quit_card_on_pause_and_settings() {
        let (mut ui, path) = super::super::tests::temporary_ui("sheet-pictures");
        ui.perform(Action::Jump("hill.question".into()));
        let mut pause = Frame::default();
        ui.pause_menu(&mut pause);
        let mut settings = Frame::default();
        ui.paint_switch_settings_preview(&mut settings);
        ui.perform(Action::Open(View::QuitConfirm));
        ui.menu.tick(1000, true);
        let quit = ui.frame();
        let dir = std::path::PathBuf::from("/opt/cursor/artifacts");
        std::fs::create_dir_all(&dir).unwrap();
        write_sheet(&dir.join("pause-menu.png"), &pause);
        write_sheet(&dir.join("settings-page.png"), &settings);
        write_sheet(&dir.join("quit-confirm.png"), &quit);
        for name in ["pause-menu.png", "settings-page.png", "quit-confirm.png"] {
            let bytes = std::fs::metadata(dir.join(name)).unwrap().len();
            // The flat ivory paper compresses far smaller than the old
            // scene-carrying sheet; this only guards against a blank render.
            assert!(bytes > 2_000, "{name} is only {bytes} bytes");
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn pause_keyboard_and_closing_animation_preserve_story_state() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-menu");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        ui.frame();
        let before = ui.director.snapshot();
        ui.pointer_moved((200., 360.));
        ui.mouse_released(winit::event::MouseButton::Left, &[]);
        assert_eq!(ui.view, View::Play);
        assert!(ui.menu.closing());
        ui.update();
        ui.perform(Action::Advance);
        assert_eq!(ui.director.snapshot(), before);
        ui.escape();
        assert_eq!(ui.view, View::Pause);
        ui.menu_key(&Key::Named(NamedKey::ArrowDown));
        ui.menu_key(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.view, View::Save);
        ui.perform(Action::Back);
        assert_eq!(ui.view, View::Pause);
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn pause_dpad_walks_the_single_column_and_wraps() {
        // 0 continue, 1 save, 2 load, 3 history, 4 settings,
        // 5 quick save, 6 quick load, 7 return to title.
        let (mut ui, path) = super::super::tests::temporary_ui("pause-dpad");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        let mut steps = Vec::new();
        for _ in 0..8 {
            ui.menu_key(&Key::Named(NamedKey::ArrowDown));
            steps.push(ui.menu.selection);
        }
        assert_eq!(steps, vec![1, 2, 3, 4, 5, 6, 7, 0]);
        ui.menu_key(&Key::Named(NamedKey::ArrowUp));
        assert_eq!(ui.menu.selection, 7, "up wraps to the last row");
        ui.menu_key(&Key::Named(NamedKey::ArrowRight));
        assert_eq!(ui.menu.selection, 0, "right advances like down");
        ui.menu_key(&Key::Named(NamedKey::ArrowLeft));
        assert_eq!(ui.menu.selection, 7, "left goes back like up");
        ui.menu_key(&Key::Named(NamedKey::Tab));
        assert_eq!(ui.menu.selection, 0);
        for index in 0..8 {
            let row = pause_row_rect(index);
            assert_eq!(row[3], super::super::design::ROW_H);
            assert!(row[0] >= PANEL[0] && row[0] + row[2] <= PANEL[0] + PANEL[2]);
            assert!(row[1] >= PANEL[1] && row[1] + row[3] <= PANEL[1] + PANEL[3]);
            if index > 0 {
                assert_eq!(row[0], pause_row_rect(0)[0], "one column");
                assert!(row[1] > pause_row_rect(index - 1)[1]);
            }
        }
        for selection in [0, 1, 2, 3, 4, 5, 6, 7] {
            ui.menu.selection = selection;
            ui.menu.tick(16, true);
            ui.frame();
        }
        assert_eq!(ui.view, View::Pause);
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn night_scene_still_gets_ivory_paper_and_ink_type() {
        let (mut ui, path) = super::super::tests::temporary_ui("night-menu");
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.state.resource = "BG031N".into();
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        let frame = ui.frame();
        let heading = frame
            .text
            .iter()
            .find(|text| text.id == "pause_title")
            .unwrap();
        // The paper is opaque ivory whatever the scene, so ink never flips
        // to white and needs no outline.
        assert_eq!(heading.color, super::super::design::INK);
        assert!(heading.style.outline.is_none());
        assert_eq!(heading.style.weight, Weight::SEMIBOLD);
        let (stage_end, _, _) = frame.frost.unwrap();
        let texture = clannad_remake::assets::art("BG031N").unwrap().texture;
        assert!(
            frame.quads[stage_end..]
                .iter()
                .all(|q| q.texture != texture),
            "the scene is not copied into the pause paper"
        );
        assert!(
            frame.quads[stage_end..].iter().any(|q| q.rect == PANEL),
            "centred paper is drawn over the frosted stage"
        );
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn original_night_scene_selects_white_without_dark_outlines() {
        let image =
            image::load_from_memory(include_bytes!("../../assets/art/chapter-one/BG031N.png"))
                .unwrap()
                .resize_exact(64, 36, image::imageops::FilterType::Triangle)
                .to_rgb8();
        let p = Palette::from_rgb(image.pixels().map(|p| p.0));
        assert!(p.dark);
        assert_eq!(p.ink, [255, 255, 255, 255]);
        assert!(p.paper.iter().all(|c| *c < 0.15));
        assert!(!Palette::from_rgb(std::iter::once([220, 230, 240])).dark);
    }
    #[test]
    fn drawer_reverses_from_current_position_and_disables_motion_immediately() {
        let mut menu = MenuState::default();
        menu.change(View::Pause, true);
        menu.tick(160, true);
        let position = menu.amount;
        assert!(position > 0. && position < 1.);
        menu.change(View::Play, true);
        assert_eq!(menu.amount, position);
        menu.tick(90, true);
        assert!(menu.amount < position);
        let position = menu.amount;
        menu.change(View::Pause, true);
        assert_eq!(menu.amount, position);
        menu.tick(440, true);
        assert_eq!(menu.amount, 1.);
        menu.change(View::Play, false);
        assert_eq!(menu.amount, 0.);
        assert!(!menu.closing());
    }
    #[test]
    fn pointer_selection_survives_gaps_and_hover_transition_is_continuous() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-hover");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        ui.pointer_moved((640., ROWS[2] + 28.));
        assert_eq!(ui.menu.selection, 2);
        assert_eq!(ui.menu.emphasis[2], 0.);
        ui.menu.tick(32, true);
        assert!(ui.menu.emphasis[2] > 0. && ui.menu.emphasis[2] < 1.);
        let intermediate = ui.menu.emphasis[2];
        ui.pointer_moved((640., 100.)); // Header, above the rows.
        assert_eq!(ui.menu.selection, 2);
        ui.pointer_moved((200., 400.)); // Outside the paper.
        assert_eq!(ui.menu.selection, 2);
        ui.pointer_moved((640., ROWS[1] + 28.));
        assert_eq!(ui.menu.selection, 1);
        assert_eq!(ui.menu.emphasis[2], intermediate);
        assert!(!ui.menu.select(1)); // No repeated focus sound on the same row.
        ui.menu.tick(500, false);
        assert_eq!(ui.menu.emphasis[1], 1.);
        assert_eq!(ui.menu.emphasis[2], 0.);
        ui.perform(Action::Open(View::Save));
        ui.perform(Action::Back);
        assert_eq!(ui.menu.selection, 1);
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn pause_date_and_chapter_are_set_in_the_paper_and_leave_with_it() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-corners");
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.state.date = "4月15日 · 第二章 · 章节名称".into();
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(140, true);
        let opening = ui.frame();
        let when = opening
            .text
            .iter()
            .find(|t| t.id == "pause_scene_date")
            .unwrap();
        assert_eq!(when.value, "4月15日 · 第二章 · 章节名称");
        assert!(when.style.right_aligned);
        // Inside the paper's column, travelling with it (still below its
        // resting place while the paper rises).
        assert!(when.rect[0] >= PANEL[0]);
        assert!(when.rect[0] + when.rect[2] <= PANEL[0] + PANEL[2]);
        assert!(when.rect[1] > PANEL[1] + 72.);
        ui.perform(Action::Back);
        ui.menu.tick(180, true);
        let closing = ui.frame();
        let fading = closing
            .text
            .iter()
            .find(|t| t.id.ends_with(&when.id))
            .unwrap();
        assert!(fading.rect[1] > when.rect[1], "metadata leaves with the paper");
        assert!(fading.color[3] < when.color[3]);
        ui.menu.tick(500, true);
        assert!(
            !ui.frame()
                .text
                .iter()
                .any(|t| t.id.starts_with("pause_scene_"))
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn pause_subpages_shrink_then_depart_before_the_next_surface_grows() {
        let (mut ui, path) = super::super::tests::temporary_ui("menu-subpages");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        ui.frame();
        let story = ui.director.snapshot();
        for view in [
            View::Save,
            View::Load,
            View::History,
            View::Settings,
            View::TitleConfirm,
        ] {
            ui.perform(Action::Open(view));
            ui.menu.tick(80, true);
            let shrinking = ui.frame();
            assert_eq!(ui.menu.drawer.amount, 1.); // Shrink before travelling.
            assert!(ui.menu.drawer.scale < 1. && ui.menu.drawer.scale > 0.94);
            assert_eq!(ui.menu.sheet.amount, 0.);
            assert!(!ui.menu.pointer_ready());
            assert_eq!(
                shrinking
                    .text
                    .iter()
                    .find(|t| t.id == "panel_heading")
                    .unwrap()
                    .color[3],
                0
            );
            assert_eq!(shrinking.frost.unwrap().2, 1.);
            ui.menu.tick(200, true);
            ui.frame();
            assert!(ui.menu.drawer.amount < 1. && ui.menu.drawer.amount > 0.);
            assert_eq!(ui.menu.sheet.amount, 0.);
            ui.menu.tick(120, true);
            let growing = ui.frame();
            assert!(ui.menu.drawer.hidden());
            assert!(ui.menu.sheet.scale > 0.92 && ui.menu.sheet.scale < 1.);
            let heading = growing
                .text
                .iter()
                .find(|t| t.id == "panel_heading")
                .unwrap();
            assert!(heading.color[3] > 0 && heading.color[3] < 255);
            assert_eq!(heading.presentation_scale, ui.menu.sheet.scale);
            assert!(
                !growing
                    .text
                    .iter()
                    .any(|t| t.id.starts_with("menu_outgoing_drawer:"))
            );
            let ids: std::collections::HashSet<_> = growing.text.iter().map(|t| &t.id).collect();
            assert_eq!(ids.len(), growing.text.len());
            // Pointer regions and text use the very same surface transform.
            let back = ui
                .buttons
                .iter()
                .find(|b| {
                    matches!(
                        b.action,
                        Action::Back | Action::ReturnFromSettings | Action::CloseHistory
                    )
                })
                .unwrap();
            let local = ui.menu.local_rect(false, back.rect);
            let screen = ui.menu.transform(false).rect(local);
            for (a, b) in screen.into_iter().zip(back.rect) {
                assert!((a - b).abs() < 0.01);
            }
            let poses = (
                ui.menu.drawer.amount,
                ui.menu.drawer.scale,
                ui.menu.sheet.amount,
                ui.menu.sheet.scale,
            );
            ui.perform(Action::Back);
            assert_eq!(
                (
                    ui.menu.drawer.amount,
                    ui.menu.drawer.scale,
                    ui.menu.sheet.amount,
                    ui.menu.sheet.scale
                ),
                poses
            );
            for _ in 0..45 {
                ui.menu.tick(16, true);
                ui.frame();
                assert!(ui.menu.drawer.amount == 0. || ui.menu.sheet.amount == 0.);
                assert_eq!(ui.menu.amount, 1.);
            }
            assert_eq!(ui.menu.drawer.amount, 1.);
            assert_eq!(ui.menu.drawer.scale, 1.);
            assert!(ui.menu.sheet.hidden());
            assert_eq!(ui.director.snapshot(), story);
        }
        // Reversing during the shrink also restores scale, even before sliding begins.
        ui.perform(Action::Open(View::Save));
        ui.menu.tick(70, true);
        let scale = ui.menu.drawer.scale;
        ui.perform(Action::Back);
        ui.menu.tick(40, true);
        assert!(ui.menu.drawer.scale > scale && ui.menu.drawer.scale < 1.);
        assert_eq!(ui.menu.sheet.amount, 0.);
        ui.menu.tick(440, true);
        assert_eq!(ui.menu.drawer.scale, 1.);
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        assert_eq!(ui.menu.offset(false), (0., 0.));
        assert_eq!(ui.menu.sheet.scale, 1.);
        assert!(ui.frame().menu_underlay_end.is_none());
        ui.perform(Action::Back);
        assert_eq!(ui.menu.offset(true), (0., 0.));
        assert_eq!(ui.menu.drawer.scale, 1.);
        assert!(ui.frame().menu_underlay_end.is_none());
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn mouse_navigation_keeps_paper_colors_stable_and_exit_monotonic_downward() {
        let (mut ui, path) = super::super::tests::temporary_ui("menu-mouse-fade");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        for resource in ["BG031", "BG031N"] {
            ui.director.state.resource = resource.into();
            for view in [
                View::Save,
                View::Load,
                View::History,
                View::Settings,
                View::TitleConfirm,
            ] {
                let paused = ui.frame();
                let original = paused
                    .quads
                    .iter()
                    .find(|q| q.rect == PANEL)
                    .unwrap()
                    .clone();
                let button = ui
                    .buttons
                    .iter()
                    .find(|b| matches!(b.action, Action::Open(target) if target == view))
                    .unwrap();
                ui.pointer_moved((button.rect[0] + 40., button.rect[1] + 20.));
                ui.mouse_released(winit::event::MouseButton::Left, &[]);
                assert_eq!(ui.view, view);
                let mut previous_top = PANEL[1];
                let mut previous_alpha = 1.;
                let mut disappeared = false;
                for _ in 0..35 {
                    ui.menu.tick(16, true);
                    let frame = ui.frame();
                    assert_eq!(frame.frost.unwrap().2, 1.);
                    let paper = frame.quads.iter().find(|q| {
                        q.rect[2] == PANEL[2]
                            && q.rect[3] == PANEL[3]
                            && q.tint[..3] == original.tint[..3]
                    });
                    if let Some(paper) = paper {
                        assert!(!disappeared, "paper reappeared in {view:?}");
                        assert!(
                            paper.rect[1] >= previous_top - 0.01,
                            "paper reversed in {view:?}"
                        );
                        assert!(paper.tint[3] <= previous_alpha);
                        // The paper colour itself never changes with the
                        // scene; only its travelling alpha does.
                        assert_eq!(paper.tint[..3], original.tint[..3]);
                        previous_top = paper.rect[1];
                        previous_alpha = paper.tint[3];
                    } else {
                        disappeared = true;
                    }
                }
                assert!(disappeared);
                ui.perform(Action::Back);
                ui.menu.tick(700, true);
            }
        }
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn pause_and_subpages_share_the_persisted_ui_font_selection() {
        let (mut ui, path) = super::super::tests::temporary_ui("menu-ui-font");
        ui.set_available_fonts(vec!["Noto Serif CJK SC".into()]);
        ui.perform(Action::SelectFont(
            FontTarget::Ui,
            "Noto Serif CJK SC".into(),
        ));
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        for view in [View::Pause, View::Settings, View::Save, View::History] {
            if view != ui.view {
                ui.perform(Action::Open(view));
            }
            let frame = ui.frame();
            let heading_id = if view == View::Pause {
                "pause_title"
            } else {
                "panel_heading"
            };
            let heading = frame.text.iter().find(|t| t.id == heading_id).unwrap();
            assert_eq!(heading.font, FontTarget::Ui);
            assert_eq!(frame.fonts.family(heading.font), "Noto Serif CJK SC");
            if view == View::Pause {
                // Row labels follow the persisted UI font selection.
                let label = frame.text.iter().find(|t| t.id == "pause0").unwrap();
                assert_eq!(label.font, FontTarget::Ui);
            }
        }
        let mut restored = Ui::new(path.clone()).unwrap();
        restored.perform(Action::Jump("hill.question".into()));
        restored.perform(Action::Open(View::Pause));
        let frame = restored.frame();
        assert_eq!(frame.fonts.family(FontTarget::Ui), "Noto Serif CJK SC");
        restored.set_available_fonts(vec!["Noto Serif CJK SC".into()]);
        restored.perform(Action::SelectFont(FontTarget::Ui, DEFAULT_FAMILY.into()));
        assert_eq!(
            restored.frame().fonts.family(FontTarget::Ui),
            DEFAULT_FAMILY
        );
        std::fs::remove_dir_all(path).ok();
    }
}
