//! Scene-aware menu surfaces and a reversible, presentation-only drawer clock.
use super::paper_layout::{GridDir, PAUSE_ACTIONS, pause_count, pause_panel, pause_slot};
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
            | View::MusicRoom
            | View::CgGallery
            | View::Achievements
            | View::Timeline
    )
}
const SHEET: Rect = [70., 55., 1140., 610.];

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
    fn hidden_scale(pause: bool) -> f32 {
        if pause { 0.94 } else { 0.92 }
    }

    fn change(&mut self, visible: bool, animate: bool, pause: bool) {
        let target = if visible { 1. } else { 0. };
        if target != self.target {
            self.from = self.amount;
            self.target = target;
            self.elapsed = 0.;
            if visible && self.amount == 0. {
                self.scale = Self::hidden_scale(pause);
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
        let nominal = super::motion::surface_ms(entering, pause);
        let duration = if self.coast > 0. { self.coast } else { nominal };
        let used = delta.min((duration - self.elapsed).max(0.));
        self.elapsed += used;
        // Every surface uses the same ease-in-out clock. In particular, exits
        // no longer shrink immediately and then fade on a second curve; that
        // split was the source of the different-feeling menu/settings motion.
        let t = (self.elapsed / duration).min(1.);
        let ease = super::motion::progress(self.elapsed, duration, true);
        if entering {
            self.amount = self.from + (self.target - self.from) * ease;
            self.scale = self.from_scale + (1. - self.from_scale) * ease;
        } else {
            self.scale = self.from_scale + (Self::hidden_scale(pause) - self.from_scale) * ease;
            self.amount = self.from * (1. - ease);
        }
        if t >= 1. {
            self.coast = 0.;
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
    emphasis: [f32; paper_layout::PAGES],
    index: Option<View>,
    pub(super) requested_page: Option<usize>,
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
            emphasis: std::array::from_fn(|index| f32::from(index == 0)),
            index: None,
            requested_page: None,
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
        motion.elapsed = 0.;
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
    pub(super) fn drawer_leaving(&self) -> bool {
        cfg!(target_os = "horizon") && self.target == 0. && self.drawer.amount > 0.
    }
    pub fn closing(&self) -> bool {
        self.target == 0. && (self.amount > 0. || self.drawer_leaving())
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
            self.emphasis = std::array::from_fn(|index| f32::from(index == 0));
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
        Some(motion::ease_in_out(t))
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
        let blend = if animate {
            super::motion::approach_factor(delta as f32, 65.)
        } else {
            1.
        };

        for (index, emphasis) in self.emphasis.iter_mut().enumerate() {
            let target = if index == self.selection { 1. } else { 0. };
            *emphasis += (target - *emphasis) * blend;
            if (*emphasis - target).abs() < 0.001 {
                *emphasis = target;
            }
        }
        if !animate {
            self.amount = self.target;
        } else if self.amount != self.target {
            self.elapsed += delta as f32;
            let ease = super::motion::progress(self.elapsed, self.duration, true);
            self.amount = self.from + (self.target - self.from) * ease;
        }
        closing && !self.closing()
    }
    pub fn offset(&self, pause: bool) -> (f32, f32) {
        if cfg!(target_os = "horizon") {
            if pause {
                return ((1280. - paper::EXTRAS_EDGE) * (1. - self.drawer.amount), 0.);
            }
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
        let dx = if pause {
            pause_panel(false)[2] * (1. - self.drawer.amount)
        } else if matches!(self.view, View::TitleConfirm | View::QuitConfirm) {
            0.
        } else {
            24. * (1. - self.sheet.amount)
        };
        (dx, 0.)
    }
    fn rigid(&self, pause: bool) -> bool {
        cfg!(target_os = "horizon") && (pause || self.sheet_slide != PanelSlide::Soft)
    }
    fn transform(&self, pause: bool) -> SurfaceTransform {
        let motion = if pause { &self.drawer } else { &self.sheet };
        let [x, y, w, h] = if pause {
            pause_panel(cfg!(target_os = "horizon"))
        } else {
            SHEET
        };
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
    fn palette(
        &mut self,
        texture: usize,
        bytes: Option<clannad_remake::asset_data::AssetData>,
        fallback: [u8; 3],
    ) -> Palette {
        if let Some(bytes) = bytes {
            *self.themes.entry(texture).or_insert_with(|| {
                image::load_from_memory(&clannad_remake::asset_data::load(bytes))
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

// Paper backgrounds only need geometry. Keep packed bytes off the resident
// cache and read them only on a palette cache miss.
fn source(
    ui: &Ui,
) -> (
    usize,
    Option<clannad_remake::asset_data::AssetData>,
    [f32; 2],
    [u8; 3],
) {
    if ui.title_background() {
        let art = ui.title_art();
        return (art.texture, Some(art.bytes), art.size, [230, 240, 235]);
    }
    let resource = ui
        .director
        .state
        .transition
        .as_ref()
        .filter(|t| t.progress(ui.director.now_ms) < 0.5)
        .map_or(ui.director.state.resource.as_str(), |t| t.from.as_str());
    if let Some(art) = clannad_remake::assets::art(resource) {
        return (art.texture, Some(art.bytes), art.size, [128, 128, 128]);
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
        bytes.map(clannad_remake::asset_data::embedded),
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
    pub(super) fn menu_scene_is_dark(&mut self) -> bool {
        let (texture, bytes, _, fallback) = source(self);
        self.menu.palette(texture, bytes, fallback).dark
    }
    // Only the history panel pushes the reading stage vertically.
    fn vertical_scene_dy(&self) -> f32 {
        if !cfg!(target_os = "horizon") {
            return 0.;
        }
        if self.menu.sheet_slide == PanelSlide::FromRight && !self.menu.sheet.hidden() {
            return 0.;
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
            self.open_navigation_confirmation();
        } else if !cfg!(target_os = "horizon")
            && matches!(self.view, View::Pause | View::Settings | View::Fonts)
        {
            self.arm_sheet_portrait();
        } else {
            self.clear_sheet_portrait();
        }
        if self.view == View::Credits {
            self.credits = super::credits::State::default();
        }
        if matches!(self.view, View::Save | View::Load) {
            if self.story_loading() {
                // The page shell slides in now. Cards are filled when the story lands,
                // instead of holding the title until every save has been parsed.
                self.note_archive_deferred();
            } else {
                self.open_archive();
            }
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
        let (a, b) = if palette.dark {
            (0.85, 0.74)
        } else {
            (0.90, 0.80)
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
    // The three indexes share the pause surface and its controller/touch routing.
    // A second Pause on the navigation stack represents the parent menu.
    pub(super) fn route_index(&mut self, action: Action) -> Action {
        match action {
            Action::Open(view @ (View::Save | View::Load | View::Settings))
                if !matches!(
                    self.view,
                    View::Settings | View::Fonts | View::Save | View::Load
                ) =>
            {
                self.menu.index = Some(view);
                self.menu.selection = 0;
                self.buttons.clear();
                if self.view == View::Pause {
                    self.restart_index();
                }
                Action::Open(View::Pause)
            }
            Action::Open(View::Pause) => {
                self.menu.index = None;
                self.menu.selection = self.menu.selection.min(PAUSE_ACTIONS - 1);
                action
            }
            Action::SettingsTab(tab)
                if self.view == View::Pause && self.menu.index == Some(View::Settings) =>
            {
                self.settings_tab = tab;
                self.menu.selection = paper_layout::SETTINGS_TABS
                    .iter()
                    .position(|x| x.0 == tab)
                    .unwrap_or(0);
                Action::Open(View::Settings)
            }
            Action::ArchivePage(page)
                if self.view == View::Pause
                    && matches!(self.menu.index, Some(View::Save | View::Load))
                    && page < paper_layout::PAGES =>
            {
                self.menu.selection = page;
                self.menu.requested_page = Some(page);
                Action::Open(self.menu.index.unwrap())
            }
            Action::Back if self.view == View::Pause => {
                if let Some(view) = self.menu.index.take() {
                    if self.navigation.last() == Some(&View::Pause) {
                        self.menu.selection = match view {
                            View::Save => 1,
                            View::Load => 2,
                            _ => 4,
                        };
                        self.navigation.pop();
                        self.restart_index();
                        return Action::Ignore;
                    }
                }
                action
            }
            _ => action,
        }
    }

    fn restart_index(&mut self) {
        self.buttons.clear();
        self.menu.drawer = SurfaceMotion::default();
        self.menu
            .drawer
            .change(true, !self.settings.no_window_animation, true);
        self.menu.emphasis = std::array::from_fn(|i| f32::from(i == self.menu.selection));
    }

    fn index_count(&self) -> usize {
        match self.menu.index {
            Some(View::Settings) => paper_layout::SETTINGS_TABS.len(),
            Some(View::Save | View::Load) => paper_layout::PAGES,
            _ => PAUSE_ACTIONS,
        }
    }

    fn index_row(&self, i: usize) -> Rect {
        let count = self.index_count() as f32;
        let step = (510. / count).min(76.);
        [775., 700. - step * (count - i as f32), 450., step - 4.]
    }

    fn index_item(&self, i: usize) -> (String, String, Action) {
        match self.menu.index {
            Some(View::Settings) => {
                let (tab, name) = paper_layout::SETTINGS_TABS[i];
                (
                    name.into(),
                    ["Display", "Text", "Reading", "Sound", "Voices", "System"][i].into(),
                    Action::SettingsTab(tab),
                )
            }
            Some(View::Save | View::Load) => {
                let first = i * paper_layout::SLOTS_PER_PAGE + 1;
                (
                    format!("第 {:02} 页", i + 1),
                    format!(
                        "{:02}  –  {:02}",
                        first,
                        first + paper_layout::SLOTS_PER_PAGE - 1
                    ),
                    Action::ArchivePage(i),
                )
            }
            _ => {
                let (cn, en, _, action) = pause_item(i);
                (cn.into(), en.into(), action)
            }
        }
    }

    fn draw_index(&mut self, f: &mut Frame) {
        use paper::{GREEN, MUTED_GREEN, ROMAN, SERIF, label};
        let edge = paper::EXTRAS_EDGE;
        let (en, cn) = match self.menu.index {
            Some(View::Settings) => ("Settings", "环境设置"),
            Some(View::Save) => ("Save", "保存故事"),
            Some(View::Load) => ("Load", "读取存档"),
            _ => ("Menu", "暂停菜单"),
        };
        self.menu.stationary_start = None;
        paper::surface(f, [edge, 0., 1280. - edge, 720.]);
        f.rect([782., 0., 21., 36.], paper::color([112, 136, 118], 1.));
        let ink = if self.view == View::Pause {
            extras::smooth(((self.menu.drawer.amount - 0.40) / 0.60).clamp(0., 1.))
        } else {
            1.
        };
        paper::ornament_ring(f, [761., 34., 155., 155.], 0.22 * ink);
        label(
            f,
            "index.back",
            "←  返回",
            [1136., 36., 118., 40.],
            17.,
            SERIF,
            MUTED_GREEN,
            ink,
        );
        label(
            f,
            "index.en",
            en,
            [781., 43., 430., 98.],
            74.,
            crate::fonts::TITLE_MENU_FACE,
            GREEN,
            ink,
        );
        label(
            f,
            "index.cn",
            cn,
            [785., 138., 168., 42.],
            23.,
            SERIF,
            GREEN,
            ink,
        );
        f.rect([907., 158., 45., 1.], paper::color(paper::GOLD, ink));
        paper::dandelion_seal(f, [966., 139., 40., 40.], ink);
        paper::title_light(f, [1032., 128., 56., 56.], 0, 0.35 * ink);
        for rect in [[0., 0., edge, 720.], [1110., 20., 160., 68.]] {
            self.buttons.push(Button {
                rect,
                action: Action::Back,
            });
        }
        for i in 0..self.index_count() {
            let (cn, en, action) = self.index_item(i);
            let rect @ [x, y, w, h] = self.index_row(i);
            let focus = self.menu.emphasis[i].max(self.touch_emphasis(&action));
            paper::row(f, rect, focus, ink);
            let mid = y + h * 0.5;
            paper::cherry_petal(
                f,
                [x + 23., mid],
                15. + focus * 5.,
                0.5,
                ink * (0.42 + 0.58 * focus),
            );
            label(
                f,
                &format!("index.cn.{i}"),
                &cn,
                [x + 57. + focus * 5., mid - 17., 208., 37.],
                22.,
                SERIF,
                GREEN,
                ink,
            );
            label(
                f,
                &format!("index.en.{i}"),
                &en,
                [x + w - 160., mid - 14., 155., 34.],
                20.,
                ROMAN,
                MUTED_GREEN,
                ink,
            );
            self.buttons.push(Button { rect, action });
        }
    }

    pub(super) fn pause_menu(&mut self, frame: &mut Frame) {
        if cfg!(target_os = "horizon") {
            self.draw_index(frame);
            return;
        }
        self.buttons.push(Button {
            rect: self.menu.local_rect(true, [0., 0., 1280., 720.]),
            action: Action::Back,
        });
        self.draw_pause_panel(frame, false);
    }

    fn draw_pause_panel(&mut self, frame: &mut Frame, grid: bool) {
        let panel = pause_panel(grid);
        self.menu.stationary_start = None;
        if grid {
            self.paper_scene(frame);
            self.arm_sheet_portrait();
            self.paint_sheet_portrait(frame, panel[0] * 0.5, 720., 400., 635.);
        }
        paper::surface(frame, panel);
        let left = panel[0] + 48.;
        paper::ornament_ring(frame, [left - 15., -28., 176., 176.], 0.18);
        paper::heading(
            frame,
            "panel_heading",
            "Menu",
            "暂停片刻",
            [left, 26., 300., 100.],
        );
        paper::dandelion_seal(frame, [left + 245., 84., 40., 40.], 0.85);
        frame.image(
            [1060., 54., 150., 34.],
            crate::render::TITLE_WORDMARK_TEXTURE,
            0.78,
        );
        let custom = self.font_preferences.text_color(FontTarget::Ui);
        for index in 0..pause_count(grid) {
            let slot = pause_slot(grid, index);
            let (chinese, english, glyph, action) = pause_item(slot.action);
            let rect @ [left, top, width, height] = slot.rect;
            let drawn_at = (frame.quads.len(), frame.text.len());
            let selected = self.menu.selection == index;
            let focus = self.menu.emphasis[index].max(self.touch_emphasis(&action));
            let shift = if self.settings.no_window_animation {
                0.
            } else {
                4. * focus
            };
            let ink = paper::action_row(frame, rect, focus, selected, custom);
            let icon = paper::color([ink[0], ink[1], ink[2]], 0.9);
            achievements::icon(
                frame,
                glyph,
                [left + 20. + shift, top + height * 0.5 - 16., 32., 32.],
                icon,
            );
            let title_top = top + (height - 62.) * 0.5;
            frame.styled_text(
                format!("pause{index}"),
                chinese,
                [left + 72. + shift, title_top, width - 100., 36.],
                23.,
                ink,
                TextStyle {
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            paper::label(
                frame,
                &format!("pause.en{index}"),
                english,
                [left + 73. + shift, title_top + 36., width - 98., 26.],
                18.,
                paper::ROMAN,
                if selected || ink == [255; 4] {
                    [ink[0], ink[1], ink[2]]
                } else {
                    paper::MUTED_GREEN
                },
                0.92,
            );
            let scale = self.touch_press_scale(&action, width);
            touch::shrink_drawn(
                frame,
                drawn_at,
                [left + width * 0.5, top + height * 0.5],
                scale,
            );
            self.buttons.push(Button { rect, action });
        }
        if !grid {
            self.menu.stationary_start = Some((frame.quads.len(), frame.text.len()));
        }
        frame.vertical_gradient(
            [0., 520., panel[0], 200.],
            paper::color([21, 57, 52], 0.),
            paper::color([21, 57, 52], 0.75),
        );
        let (date, chapter) = self
            .director
            .state
            .date
            .split_once('·')
            .unwrap_or((&self.director.state.date, ""));
        for (id, value, top, size) in [
            ("pause_scene_date", date, 594., 27.),
            ("pause_scene_chapter", chapter, 642., 20.),
        ] {
            if !value.trim().is_empty() {
                frame.text(
                    id,
                    value.trim(),
                    [48., top, panel[0] - 96., 42.],
                    size,
                    [255; 4],
                );
            }
        }
    }

    pub(super) fn pause_pointer_moved(&mut self, pointer: (f32, f32)) {
        if self.view != View::Pause || !self.menu.pointer_ready() {
            return;
        }
        let local = self.menu.local_point(true, pointer);
        if cfg!(target_os = "horizon") {
            if let Some(i) = (0..self.index_count()).find(|&i| contains(self.index_row(i), local))
                && self.menu.select(i)
            {
                self.audio.play_menu_hover();
            }
            return;
        }
        let grid = cfg!(target_os = "horizon");
        if let Some(index) =
            (0..pause_count(grid)).find(|&index| contains(pause_slot(grid, index).rect, local))
            && self.menu.select(index)
        {
            self.audio.play_menu_hover();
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
                if cfg!(target_os = "horizon") {
                    let count = self.index_count();
                    let step = if matches!(key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft))
                    {
                        count - 1
                    } else {
                        1
                    };
                    if self.menu.select((self.menu.selection + step) % count) {
                        self.audio.play_menu_hover();
                    }
                    return Some(Signal::None);
                }
                let grid = cfg!(target_os = "horizon");
                let slot = pause_slot(grid, self.menu.selection);
                let index = match key {
                    Key::Named(NamedKey::Tab) => (self.menu.selection + 1) % pause_count(grid),
                    Key::Named(NamedKey::ArrowUp) => slot.step(GridDir::Up),
                    Key::Named(NamedKey::ArrowDown) => slot.step(GridDir::Down),
                    Key::Named(NamedKey::ArrowLeft) if grid => slot.step(GridDir::Left),
                    Key::Named(NamedKey::ArrowRight) if grid => slot.step(GridDir::Right),
                    _ => return None,
                };
                if self.menu.select(index) {
                    self.audio.play_menu_hover();
                }
                Some(Signal::None)
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                if cfg!(target_os = "horizon") {
                    let action = self.index_item(self.menu.selection).2;
                    return Some(self.perform(action));
                }
                let slot = pause_slot(cfg!(target_os = "horizon"), self.menu.selection);
                let action = pause_item(slot.action).3;
                Some(self.perform(action))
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
                        [35, 51, 57] => super::paper::INK,
                        [95, 109, 108] => super::paper::MUTED,
                        [151, 65, 84] => super::paper::ACCENT,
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
                    .take()
                    .filter(|_| self.view == View::Pause)
                    .map(|(quads, text)| (quads - start.0, text - start.1)),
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
                let opacity = if self.menu.rigid(layer.pause) {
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

fn pause_item(index: usize) -> (&'static str, &'static str, &'static str, Action) {
    match index {
        0 => ("继续阅读", "Resume", "flower", Action::Back),
        1 => ("保存故事", "Save", "book", Action::Open(View::Save)),
        2 => ("读取存档", "Load", "ribbon", Action::Open(View::Load)),
        3 => ("历史记录", "History", "star", Action::Open(View::History)),
        4 => ("环境设置", "Settings", "leaf", Action::Open(View::Settings)),
        5 => ("快速保存", "Quick Save", "book", Action::Save(0)),
        6 => ("快速读取", "Quick Load", "ribbon", Action::Load(0)),
        _ => (
            "返回标题",
            "Title",
            "home",
            Action::Open(View::TitleConfirm),
        ),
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
    #[cfg(target_os = "horizon")]
    fn switch_index_navigation() {
        let (mut ui, path) = super::super::tests::temporary_ui("drawer-navigation");
        let settle = |ui: &mut Ui| {
            ui.menu.tick(1600, true);
            ui.frame()
        };
        ui.perform(Action::Open(View::Settings));
        let frame = settle(&mut ui);
        assert_eq!(ui.view, View::Pause);
        assert_eq!(ui.menu.index, Some(View::Settings));
        assert!(frame.text.iter().all(|t| t.id.starts_with("index.")));
        assert_eq!(ui.buttons.len(), 8);
        ui.perform(Action::SettingsTab(5));
        settle(&mut ui);
        assert_eq!(ui.view, View::Settings);
        assert_eq!(ui.settings_tab, 5);
        ui.escape();
        settle(&mut ui);
        ui.escape();
        settle(&mut ui);
        assert_eq!(ui.view, View::Title);
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(130, true);
        let (dx, dy) = ui.menu.offset(true);
        assert!(dx > 0. && dx < 564. && dy == 0.);
        settle(&mut ui);
        for v in [View::Save, View::Load, View::Settings] {
            ui.perform(Action::Open(v));
            let f = settle(&mut ui);
            assert_eq!(ui.menu.index, Some(v));
            assert_eq!(ui.view, View::Pause);
            assert!(f.text.iter().all(|t| t.id.starts_with("index.")));
            ui.pause_key(&Key::Named(NamedKey::ArrowUp));
            assert_eq!(ui.menu.selection, ui.index_count() - 1);
            ui.pause_key(&Key::Named(NamedKey::Enter));
            settle(&mut ui);
            assert_eq!(ui.view, v);
            if v != View::Settings {
                assert!(ui.menu.requested_page.is_none());
                assert_eq!(ui.archive.current_page(), 9);
            }
            ui.escape();
            settle(&mut ui);
            assert_eq!(ui.menu.index, Some(v));
            ui.escape();
            settle(&mut ui);
            assert_eq!(ui.menu.index, None);
            assert_eq!(ui.view, View::Pause);
        }
        ui.escape();
        settle(&mut ui);
        assert_eq!(ui.view, View::Play);
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn pause_layout_keeps_actions_and_labels_in_the_same_touch_targets() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-grid-contrast");
        for grid in [false, true] {
            for selection in 0..pause_count(grid) {
                ui.menu.selection = selection;
                ui.menu.tick(0, false);
                ui.buttons.clear();
                let mut frame = Frame::default();
                ui.draw_pause_panel(&mut frame, grid);
                assert_eq!(ui.buttons.len(), pause_count(grid));
                for (index, button) in ui.buttons.iter().enumerate() {
                    let slot = pause_slot(grid, index);
                    assert_eq!(button.rect, slot.rect);
                    assert_eq!(
                        format!("{:?}", button.action),
                        format!("{:?}", pause_item(slot.action).3)
                    );
                    let label = frame
                        .text
                        .iter()
                        .find(|text| text.id == format!("pause{index}"))
                        .unwrap();
                    assert!(label.size >= 22.);
                    assert!(
                        label.rect[0] >= slot.rect[0]
                            && label.rect[0] + label.rect[2] <= slot.rect[0] + slot.rect[2]
                    );
                    assert!(
                        label.rect[1] >= slot.rect[1]
                            && label.rect[1] + label.rect[3] <= slot.rect[1] + slot.rect[3]
                    );
                    if index == selection {
                        assert_eq!(label.color, [255; 4]);
                        assert!(frame.quads.iter().any(|quad| quad.rect == slot.rect
                            && quad.tint[0] < 0.2
                            && quad.tint[3] == 1.));
                    } else {
                        assert_eq!(label.color, paper::INK);
                    }
                }
                assert!(
                    frame
                        .text
                        .iter()
                        .all(|text| !text.id.contains("dialogue") && text.id != "pause_speaker")
                );
                assert!(
                    frame
                        .quads
                        .iter()
                        .any(|quad| quad.texture == crate::render::ACHIEVEMENT_ICONS_TEXTURE)
                );
                assert!(frame.quads.iter().any(|quad| quad.rect == pause_panel(grid)
                    && quad.tint[..3] != quad.bottom_tint[..3]));
            }
        }
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn paper_surfaces_render_alongside_quit_confirmation() {
        let (mut ui, path) = super::super::tests::temporary_ui("sheet-pictures");
        ui.perform(Action::Jump("hill.question".into()));
        let mut pause = Frame::default();
        ui.draw_pause_panel(&mut pause, true);
        let mut settings = Frame::default();
        ui.draw_settings(&mut settings);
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
            assert!(bytes > 8_000, "{name} is only {bytes} bytes");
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
        ui.pointer_moved((300., 360.));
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
    fn dpad_down_walks_the_pause_grid_by_rows_past_four_presses() {
        // 0 continue
        // 1 save    2 load
        // 3 history 4 settings
        // 5 quick   6 quick load
        // 7 title
        let mut selection = 0;
        let mut steps = Vec::new();
        for _ in 0..6 {
            selection = pause_slot(true, selection).step(GridDir::Down);
            steps.push(selection);
            assert!(selection < 8);
        }
        assert_eq!(steps, vec![1, 3, 5, 7, 0, 1]);
        let start = pause_slot(true, 0).rect;
        let first = pause_slot(true, steps[0]).rect;
        assert!(first[1] > start[1] && start[2] > first[2]);
        for index in 0..PAUSE_ACTIONS {
            assert!(pause_slot(true, index).rect[3] >= 96.);
        }

        let (mut ui, path) = super::super::tests::temporary_ui("pause-dpad-down");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Pause));
        for selection in [0, 1, 2, 3, 4, 5, 6, 7] {
            ui.menu.selection = selection;
            ui.menu.tick(16, true);
            ui.frame();
        }
        assert_eq!(ui.view, View::Pause);
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn night_menu_preserves_the_scene_and_uses_dark_ink_on_paper() {
        let (mut ui, path) = super::super::tests::temporary_ui("night-menu");
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.state.resource = "BG031N".into();
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(440, true);
        let frame = ui.frame();
        let heading = frame
            .text
            .iter()
            .find(|text| text.id == "panel_heading")
            .unwrap();
        assert_eq!(heading.color, paper::INK);
        assert!(heading.style.outline.is_none());
        assert_eq!(heading.style.weight, Weight::SEMIBOLD);
        let (stage_end, _, _) = frame.frost.unwrap();
        assert!(
            frame.quads[stage_end..]
                .iter()
                .any(|quad| quad.tint[..3] != quad.bottom_tint[..3]
                    && quad.rect == pause_panel(false))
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
        let load = pause_slot(false, 2).rect;
        ui.pointer_moved((load[0] + 40., load[1] + 24.));
        assert_eq!(ui.menu.selection, 2);
        ui.menu.tick(32, true);
        let intermediate = ui.menu.emphasis[2];
        assert!(intermediate > 0. && intermediate < 1.);
        ui.pointer_moved((load[0] + 40., load[1] + load[3] + 2.));
        assert_eq!(ui.menu.selection, 2);
        ui.pointer_moved((300., 400.));
        assert_eq!(ui.menu.selection, 2);
        let save = pause_slot(false, 1).rect;
        ui.pointer_moved((save[0] + 40., save[1] + 24.));
        assert_eq!(ui.menu.emphasis[2], intermediate);
        assert!(!ui.menu.select(1));
        ui.menu.tick(500, false);
        assert_eq!(ui.menu.emphasis[1], 1.);
        ui.perform(Action::Open(View::Save));
        ui.perform(Action::Back);
        assert_eq!(ui.menu.selection, 1);
        std::fs::remove_dir_all(path).ok();
    }
    #[test]
    fn pause_corner_metadata_fades_in_place_and_disappears_with_menu() {
        let (mut ui, path) = super::super::tests::temporary_ui("pause-corners");
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.state.date = "4月15日 · 第二章 · 章节名称".into();
        ui.perform(Action::Open(View::Pause));
        ui.menu.tick(140, true);
        let opening = ui.frame();
        let chapter = opening
            .text
            .iter()
            .find(|t| t.id == "pause_scene_chapter")
            .unwrap();
        assert_eq!(chapter.value, "第二章 · 章节名称");
        assert!(chapter.rect[0] + chapter.rect[2] <= pause_panel(false)[0]);
        ui.perform(Action::Back);
        ui.menu.tick(180, true);
        let closing = ui.frame();
        let fading = closing
            .text
            .iter()
            .find(|t| t.id.ends_with(&chapter.id))
            .unwrap();
        assert_eq!(fading.rect, chapter.rect);
        assert!(fading.color[3] < chapter.color[3]);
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
    fn pause_subpages_leave_before_the_next_surface_opens() {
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
            assert!(ui.menu.drawer.amount < 1. && ui.menu.drawer.amount > 0.);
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
    fn mouse_navigation_keeps_surface_colors_stable_and_drawer_exit_monotonic() {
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
                    .find(|quad| {
                        quad.rect == pause_panel(false) && quad.tint[..3] != quad.bottom_tint[..3]
                    })
                    .unwrap();
                let button = ui
                    .buttons
                    .iter()
                    .find(|b| matches!(b.action, Action::Open(target) if target == view))
                    .unwrap();
                ui.pointer_moved((button.rect[0] + 40., button.rect[1] + 20.));
                ui.mouse_released(winit::event::MouseButton::Left, &[]);
                assert_eq!(ui.view, view);
                let mut previous_left = pause_panel(false)[0];
                let mut previous_alpha = 1.;
                let mut disappeared = false;
                for _ in 0..35 {
                    ui.menu.tick(16, true);
                    let frame = ui.frame();
                    assert_eq!(frame.frost.unwrap().2, 1.);
                    let drawer = frame.quads.iter().find(|quad| {
                        quad.tint[..3] != quad.bottom_tint[..3]
                            && quad.rect[3] > 650.
                            && quad.rect[2] < 600.
                    });
                    if let Some(drawer) = drawer {
                        assert!(!disappeared, "drawer reappeared in {view:?}");
                        assert!(
                            drawer.rect[0] >= previous_left - 0.01,
                            "drawer reversed in {view:?}"
                        );
                        assert!(drawer.tint[3] <= previous_alpha);
                        assert_eq!(&drawer.tint[..3], &original.tint[..3]);
                        assert_eq!(&drawer.bottom_tint[..3], &original.bottom_tint[..3]);
                        previous_left = drawer.rect[0];
                        previous_alpha = drawer.tint[3];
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
            let heading = frame.text.iter().find(|t| t.id == "panel_heading").unwrap();
            assert_eq!(heading.font, FontTarget::Ui);
            assert_eq!(frame.fonts.family(heading.font), "Noto Serif CJK SC");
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
