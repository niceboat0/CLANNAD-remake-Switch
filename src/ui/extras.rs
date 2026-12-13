//! The title and the collection share one grove throughout the paper transition.
use super::settings_design::{
    cherry_petal, color, dandelion_seal, line, ornament_ring, rounded_all_corners,
    title_light,
};
use super::*;
use crate::{
    fonts::TITLE_MENU_FACE,
    render::{TITLE_BACKGROUND_TEXTURE, TITLE_WORDMARK_TEXTURE, UiIcon, scene_texture},
};
use winit::keyboard::{Key, NamedKey};

pub(super) const SERIF: &str = "Noto Serif CJK SC";
pub(super) const ROMAN: &str = "EB Garamond";
pub(super) const GREEN: [u8; 3] = [38, 72, 62];
pub(super) const MUTED_GREEN: [u8; 3] = [85, 108, 93];
const EDGE: f32 = 716.8;
const ROW_HEIGHT: f32 = 60.;
/// Paper spacing step between rows. The old list stacked rows with no gap.
const ROW_GAP: f32 = 2.;
/// Clears the "特别收录" line and seal, which end at y=328; six rows end at y=704.
const ROW_TOP: f32 = 334.;
const ENTRIES: [(Action, Option<&str>, &str, &str); 6] = [
    (Action::Open(View::MusicRoom), Some("音乐鉴赏"), "Music Room", "BG303"),
    (Action::Open(View::CgGallery), Some("CG 鉴赏"), "CG Gallery", "FGKT01A"),
    (Action::StartAfterStory, None, "After Story", "BG315"),
    (Action::Open(View::Credits), Some("制作人员"), "Staff", "uphill"),
    (Action::Open(View::Achievements), Some("本地成就"), "Achievements", "grove"),
    (Action::Open(View::LegacyImport), Some("导入原版存档"), "Import Saves", "uphill"),
];

fn row(index: usize) -> Rect {
    [
        782.,
        ROW_TOP + index as f32 * (ROW_HEIGHT + ROW_GAP),
        432.,
        ROW_HEIGHT,
    ]
}

#[derive(Default)]
pub(super) struct State {
    pub progress: f32,
    focus: Option<usize>,
    scenery: [f32; ENTRIES.len()],
}

/// Pages that paint themselves with no menu sheet. They fade and rise on the way in,
/// and fade out before the view actually changes.
pub(super) fn fades_page(view: View) -> bool {
    matches!(
        view,
        View::MusicRoom | View::CgGallery | View::Achievements | View::Timeline
    )
}
const PAGE_OPEN_MS: f32 = 260.;
const PAGE_CLOSE_MS: f32 = 220.;

pub(super) struct PageMotion {
    view: View,
    pub amount: f32,
    from: f32,
    target: f32,
    elapsed: f32,
    pending: Option<Action>,
    pub skip_defer: bool,
    /// Finger-release settle length. 0 uses the nominal clock.
    coast: f32,
}
impl Default for PageMotion {
    fn default() -> Self {
        Self {
            view: View::Title,
            amount: 1.,
            from: 1.,
            target: 1.,
            elapsed: 0.,
            pending: None,
            skip_defer: false,
            coast: 0.,
        }
    }
}
impl PageMotion {
    fn tick(&mut self, delta: f32) -> Option<Action> {
        if (self.amount - self.target).abs() < 0.001 {
            self.amount = self.target;
            return self.pending.take();
        }
        let nominal = if self.target >= self.from {
            super::motion::paced(PAGE_OPEN_MS, 400.)
        } else {
            super::motion::paced(PAGE_CLOSE_MS, 360.)
        };
        let duration = if self.coast > 0. { self.coast } else { nominal };
        self.elapsed += delta;
        let t = (self.elapsed / duration).min(1.);
        let ease = if super::motion::console_motion() {
            super::motion::ease_in_out(t)
        } else if self.target >= self.from {
            1. - (1. - t).powi(3)
        } else {
            t * t * (3. - 2. * t)
        };
        self.amount = self.from + (self.target - self.from) * ease;
        if t >= 1. {
            self.coast = 0.;
            self.amount = self.target;
            self.pending.take()
        } else {
            None
        }
    }
}

pub(super) fn fade_contents(f: &mut Frame, start: (usize, usize), amount: f32, dy: f32) {
    for quad in &mut f.quads[start.0..] {
        quad.tint[3] *= amount;
        quad.bottom_tint[3] *= amount;
        quad.overlay_tint[3] *= amount;
        quad.bottom_overlay_tint[3] *= amount;
        quad.rect[1] += dy;
        quad.pivot[1] += dy;
    }
    for text in &mut f.text[start.1..] {
        text.color[3] = (text.color[3] as f32 * amount) as u8;
        text.rect[1] += dy;
        if let Some(clip) = text.clip.as_mut() {
            clip[1] += dy;
        }
        if let Some((color, _)) = text.style.shadow.as_mut() {
            color[3] = (color[3] as f32 * amount) as u8;
        }
        if let Some((color, _)) = text.style.outline.as_mut() {
            color[3] = (color[3] as f32 * amount) as u8;
        }
    }
}

pub(super) fn label(
    f: &mut Frame,
    id: &str,
    value: &str,
    rect: Rect,
    size: f32,
    face: &'static str,
    rgb: [u8; 3],
    alpha: f32,
) {
    ui_label(f, id, value, rect, size, rgb, alpha);
    f.text.last_mut().unwrap().set_fixed_font(face);
}
fn ui_label(
    f: &mut Frame,
    id: &str,
    value: &str,
    rect: Rect,
    size: f32,
    rgb: [u8; 3],
    alpha: f32,
) {
    f.text(
        id,
        value,
        rect,
        size,
        [rgb[0], rgb[1], rgb[2], (alpha * 255.) as u8],
    );
}
pub(super) fn cover(f: &mut Frame, resource: &str, rect: Rect, anchor: f32, alpha: f32) {
    if alpha <= 0. {
        return;
    }
    let (texture, size) = match resource {
        "grove" => (TITLE_BACKGROUND_TEXTURE, [1672., 941.]),
        "uphill" => (scene_texture(Scene::Uphill), [1672., 941.]),
        id => {
            let art = clannad_remake::assets::art(id).expect("catalog background");
            (art.texture, art.size)
        }
    };
    let scale = (rect[2] / size[0]).max(rect[3] / size[1]);
    let w = rect[2] / (scale * size[0]);
    let h = rect[3] / (scale * size[1]);
    f.image(rect, texture, alpha);
    f.quads.last_mut().unwrap().uv = [(1. - w) * anchor, (1. - h) * 0.5, w, h];
}
/// Places a block of authored 1280 × 720 coordinates onto another area of the viewport.
/// The Switch spreads the collection pages over the whole screen this way, while the
/// desktop keeps the original compositions (`Fit::NONE`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fit {
    scale: [f32; 2],
    offset: [f32; 2],
}
impl Fit {
    pub(super) const NONE: Self = Self {
        scale: [1., 1.],
        offset: [0., 0.],
    };
    /// The authored rectangle `from` lands exactly on `to`.
    pub(super) fn stretch(from: Rect, to: Rect) -> Self {
        let scale = [to[2] / from[2], to[3] / from[3]];
        Self {
            scale,
            offset: [to[0] - from[0] * scale[0], to[1] - from[1] * scale[1]],
        }
    }
    /// A uniform zoom that moves the authored point `from` onto `to`.
    pub(super) fn zoom(scale: f32, from: [f32; 2], to: [f32; 2]) -> Self {
        Self {
            scale: [scale; 2],
            offset: [to[0] - from[0] * scale, to[1] - from[1] * scale],
        }
    }
    /// The fit on the Switch, the authored layout elsewhere.
    pub(super) fn console(self) -> Self {
        if cfg!(target_os = "horizon") {
            self
        } else {
            Self::NONE
        }
    }
    pub(super) fn point(self, p: [f32; 2]) -> [f32; 2] {
        [
            p[0] * self.scale[0] + self.offset[0],
            p[1] * self.scale[1] + self.offset[1],
        ]
    }
    pub(super) fn rect(self, r: Rect) -> Rect {
        let [x, y] = self.point([r[0], r[1]]);
        [x, y, r[2] * self.scale[0], r[3] * self.scale[1]]
    }
    /// A viewport pointer in authored coordinates; the "no pointer" marker stays as it is.
    pub(super) fn inverse(self, p: (f32, f32)) -> (f32, f32) {
        if p == (-1., -1.) {
            return p;
        }
        (
            (p.0 - self.offset[0]) / self.scale[0],
            (p.1 - self.offset[1]) / self.scale[1],
        )
    }
    /// Moves the quads, text and buttons added since `start` onto the fitted area.
    pub(super) fn apply(self, f: &mut Frame, start: (usize, usize), buttons: &mut [Button]) {
        if self == Self::NONE {
            return;
        }
        let size = self.scale[0].min(self.scale[1]);
        for q in &mut f.quads[start.0..] {
            q.rect = self.rect(q.rect);
            q.pivot = self.point(q.pivot);
            // Shapes 15–18 keep animation values (stroke progress, disc spin) here.
            if !(15. ..=18.).contains(&q.shape) {
                q.rounding = q.rounding.map(|value| value * size);
            }
        }
        for t in &mut f.text[start.1..] {
            let [x, y] = self.point([t.rect[0], t.rect[1]]);
            t.rect[0] = x;
            t.rect[1] = y;
            t.presentation_scale *= size;
            t.clip = t.clip.map(|clip| self.rect(clip));
        }
        for b in buttons {
            b.rect = self.rect(b.rect);
        }
    }
}
/// On the Switch, widens short buttons to a 48 px finger target around their middle.
pub(super) fn touch_targets(buttons: &mut [Button]) {
    if !cfg!(target_os = "horizon") {
        return;
    }
    for b in buttons {
        if b.rect[3] < 48. {
            b.rect[1] -= (48. - b.rect[3]) / 2.;
            b.rect[3] = 48.;
        }
    }
}
/// Where the next `Fit::apply` starts.
pub(super) fn mark(f: &Frame) -> (usize, usize) {
    (f.quads.len(), f.text.len())
}
pub(super) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl Ui {
    pub(super) fn sync_page_motion(&mut self) {
        if self.page.pending.is_some() {
            return;
        }
        if self.page.view == self.view {
            return;
        }
        let enter = fades_page(self.view) && !self.settings.no_window_animation;
        self.page.view = self.view;
        if enter {
            self.page.from = 0.;
            self.page.amount = 0.;
            self.page.target = 1.;
            self.page.elapsed = 0.;
        } else {
            self.page.from = 1.;
            self.page.amount = 1.;
            self.page.target = 1.;
            self.page.elapsed = 0.;
        }
    }
    /// Hold this close until the page has faded. False when the action should run now.
    pub(super) fn defer_page_close(&mut self, action: Action) -> bool {
        if self.page.skip_defer {
            self.page.skip_defer = false;
            return false;
        }
        if self.page.pending.is_some() {
            return true;
        }
        if self.settings.no_window_animation || !fades_page(self.view) {
            return false;
        }
        self.page.from = self.page.amount;
        self.page.target = 0.;
        self.page.elapsed = 0.;
        self.page.pending = Some(action);
        self.last_tick = Instant::now();
        true
    }
    pub(super) fn page_is_leaving(&self) -> bool {
        self.page.pending.is_some()
    }
    /// The collection page sits where the finger left it. `tick_page` will not
    /// move it until `release_page` aims it at an edge.
    pub(super) fn hold_page(&mut self, shown: f32) {
        let shown = shown.clamp(0., 1.);
        self.page.amount = shown;
        self.page.from = shown;
        self.page.target = shown;
        self.page.elapsed = 0.;
    }
    pub(super) fn release_page(&mut self, goal: f32, rate: f32) {
        self.page.from = self.page.amount;
        self.page.target = goal.clamp(0., 1.);
        self.page.elapsed = 0.;
        let nominal = if self.page.target >= self.page.from {
            super::motion::paced(PAGE_OPEN_MS, 400.)
        } else {
            super::motion::paced(PAGE_CLOSE_MS, 360.)
        };
        self.page.coast = super::motion::settle_ms(nominal, self.page.from, self.page.target, rate);
    }
    pub(super) fn tick_page(&mut self, delta: u64) {
        self.sync_page_motion();
        if let Some(action) = self.page.tick(delta as f32) {
            self.page.skip_defer = true;
            let _ = self.perform(action);
        }
    }
    fn draw_page_underlay(&mut self, f: &mut Frame) {
        let back = self.navigation.last().copied().unwrap_or(self.previous);
        match back {
            View::Extras => {
                let progress = self.extras.progress;
                let view = self.view;
                self.extras.progress = 1.;
                self.view = View::Extras;
                self.draw_extras(f);
                self.view = view;
                self.extras.progress = progress;
                self.buttons.clear();
            }
            View::Play | View::Pause | View::End => {
                self.draw_story_stage(f, &self.director.state, self.director.now_ms, false, false);
            }
            _ => self.draw_title_background(f),
        }
    }
    pub(super) fn draw_faded_page(
        &mut self,
        f: &mut Frame,
        draw: impl FnOnce(&mut Self, &mut Frame),
    ) {
        self.sync_page_motion();
        let amount = self.page.amount;
        let start = if amount < 0.999 {
            self.draw_page_underlay(f);
            self.buttons.clear();
            let split = (f.quads.len(), f.text.len());
            // Quads are drawn before text inside one compositor layer. Without
            // this split the underlay's text (the EXTRAS panel) is painted
            // after the incoming page's quads and sits on top of it.
            f.menu_underlay_end = Some(split);
            split
        } else {
            (f.quads.len(), f.text.len())
        };
        draw(self, f);
        if amount < 0.999 {
            // Horizontal push: the new page comes in from the right and the extras
            // page leaves to the left with it. No fade — the underlay stays in its
            // own layer, underneath, because of the split above.
            let travel = (1. - amount) * 1280.;
            for quad in &mut f.quads[..start.0] {
                quad.rect[0] -= amount * 1280.;
                quad.pivot[0] -= amount * 1280.;
            }
            for text in &mut f.text[..start.1] {
                text.rect[0] -= amount * 1280.;
                if let Some(clip) = text.clip.as_mut() {
                    clip[0] -= amount * 1280.;
                }
            }
            for quad in &mut f.quads[start.0..] {
                quad.rect[0] += travel;
                quad.pivot[0] += travel;
            }
            for text in &mut f.text[start.1..] {
                text.rect[0] += travel;
                if let Some(clip) = text.clip.as_mut() {
                    clip[0] += travel;
                }
            }
            let n = self.buttons.len();
            for button in &mut self.buttons[..n] {
                button.rect[0] += travel;
            }
            f.underlay_clip = None;
        }
    }
    pub(super) fn collection_view_changed(&mut self, before: View) {
        if before == View::MusicRoom {
            self.leave_music_room();
        }
        match self.view {
            View::Extras => {
                if before == View::Title {
                    self.extras = State::default();
                    if self.settings.no_window_animation {
                        self.extras.progress = 1.;
                    }
                } else {
                    self.extras.progress = 1.;
                    self.extras.focus = ENTRIES.iter().position(|(action, ..)| {
                        matches!(action, Action::Open(view) if *view == before)
                    });
                }
            }
            View::LegacyImport if before == View::Extras => self.extras.progress = 1.,
            View::MusicRoom => self.enter_music_room(),
            View::CgGallery => self.cg_gallery.enter(!self.settings.no_window_animation),
            View::Title if matches!(before, View::Extras | View::Timeline) => {
                self.focus_title_view(before);
                if self.settings.no_window_animation {
                    self.extras.progress = 0.;
                }
            }
            _ => self.extras.progress = 0.,
        }
    }
    pub(super) fn tick_collection(&mut self, elapsed: u64) {
        if self.view == View::CgGallery {
            self.cg_gallery
                .tick(elapsed, !self.settings.no_window_animation);
            return;
        }
        if self.view == View::MusicRoom {
            self.tick_music_room(elapsed);
            return;
        }
        let opening = self.view == View::Extras;
        if !opening && !(self.view == View::Title && self.extras.progress > 0.) {
            return;
        }
        let step = if self.settings.no_window_animation {
            1.
        } else {
            elapsed as f32
                / super::motion::paced(
                    if opening { 600. } else { 350. },
                    if opening { 720. } else { 480. },
                )
        };
        self.extras.progress =
            (self.extras.progress + if opening { step } else { -step }).clamp(0., 1.);
        for (i, alpha) in self.extras.scenery.iter_mut().enumerate() {
            let target = f32::from(opening && self.extras.focus == Some(i));
            let delta = if self.settings.no_window_animation {
                1.
            } else {
                super::motion::paced(elapsed as f32 / 550., elapsed as f32 / 800.)
            };
            *alpha += (target - *alpha).clamp(-delta, delta);
        }
    }
    pub(super) fn collection_pointer(&mut self, pointer: (f32, f32)) {
        if self.view == View::Extras && self.extras.progress >= 1. {
            self.extras.focus = (0..ENTRIES.len()).find(|&index| contains(row(index), pointer));
        } else if self.view == View::MusicRoom {
            self.music_drag(pointer);
        }
    }
    pub(super) fn collection_key(&mut self, key: &Key) -> Option<Signal> {
        if self.view == View::CgGallery {
            return self.gallery_key(key);
        }
        if self.view == View::MusicRoom {
            return self.music_key(key);
        }
        if self.view == View::Achievements {
            return self.achievement_key(key);
        }
        if self.view == View::Title && self.extras.progress > 0. {
            return Some(Signal::None);
        }
        if self.view != View::Extras {
            return None;
        }
        if self.extras.progress < 1. && !matches!(key, Key::Named(NamedKey::Escape)) {
            return Some(Signal::None);
        }
        match key {
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => {
                let up = matches!(key, Key::Named(NamedKey::ArrowUp));
                let len = ENTRIES.len();
                self.extras.focus = Some(match (self.extras.focus, up) {
                    (None, false) => 0,
                    (None, true) => len - 1,
                    (Some(i), false) => (i + 1) % len,
                    (Some(i), true) => (i + len - 1) % len,
                });
                Some(Signal::None)
            }
            Key::Named(NamedKey::Space | NamedKey::Enter) => {
                Some(self.perform(ENTRIES[self.extras.focus.unwrap_or(0)].0.clone()))
            }
            _ => None,
        }
    }
    pub(super) fn draw_extras(&mut self, f: &mut Frame) {
        let t = self.extras.progress;
        let opening = self.view == View::Extras;
        let pan = smooth(t);
        let edge = 1280. - (1280. - EDGE) * pan;
        self.draw_title_background(f);
        for q in &mut f.quads {
            q.rect[0] -= 0.35 * (1280. - edge);
        }
        for (i, &(_, _, _, resource)) in ENTRIES.iter().enumerate() {
            cover(
                f,
                resource,
                [0., 0., edge, 720.],
                0.5,
                self.extras.scenery[i] * pan,
            );
        }
        f.vertical_gradient(
            [0., 525., edge, 195.],
            color([21, 57, 52], 0.),
            color([21, 57, 52], 0.55 * pan),
        );
        f.image([53., 642., 163., 37.], TITLE_WORDMARK_TEXTURE, pan);
        let logo = f.quads.last_mut().unwrap();
        logo.overlay_tint = color([251, 248, 231], 1.);
        logo.bottom_overlay_tint = logo.overlay_tint;
        if t < 1. {
            let chrome = if opening {
                1. - smooth(t / 0.25)
            } else {
                1. - smooth(t / 0.47)
            };
            let choice = if opening {
                1. - smooth((t - 0.1) / 0.25)
            } else {
                chrome
            };
            self.title_layers(f, chrome, choice, false);
        }
        let x = edge - EDGE;
        f.horizontal_gradient(
            [edge, 0., 1280. - EDGE, 720.],
            color([228, 234, 216], 1.),
            color([250, 249, 239], 1.),
        );
        f.rect([edge, 0., 4., 720.], color([66, 91, 73], 1.));
        f.rect([edge + 5., 0., 1., 720.], color([181, 157, 105], 1.));
        f.rect([782. + x, 0., 21., 36.], color([112, 136, 118], 1.));
        let ink = if opening {
            smooth((t - 0.58) / 0.42)
        } else {
            smooth((t - 0.72) / 0.28)
        };
        if ink <= 0. {
            return;
        }
        let dx = x + 9. * (1. - ink);
        if super::touch::ENABLED && opening && t >= 1. {
            // On the Switch, tapping the artwork beside the panel closes it, like B. Pushed
            // first so every panel control keeps priority; it shows no press feedback.
            self.buttons.push(Button {
                rect: [0., 0., edge, 720.],
                action: Action::Back,
            });
        }
        ui_label(
            f,
            "extras.back",
            "←  返回标题",
            [1128. + x, 38., 132., 40.],
            16.,
            MUTED_GREEN,
            ink,
        );
        ornament_ring(f, [760. + dx, 120., 220., 220.], 0.22 * ink);
        label(
            f,
            "extras.heading",
            "Extras",
            [781. + dx, 141., 450., 142.],
            99.,
            TITLE_MENU_FACE,
            GREEN,
            ink,
        );
        ui_label(
            f,
            "extras.cn",
            "特别收录",
            [785. + dx, 268., 170., 40.],
            24.,
            GREEN,
            ink,
        );
        f.rect([902. + dx, 302., 45., 1.], color([155, 129, 76], ink));
        dandelion_seal(f, [968. + dx, 284., 44., 44.], ink);
        title_light(f, [1032. + dx, 276., 56., 56.], 0, 0.35 * ink);
        title_light(f, [1188. + dx, 250., 40., 40.], 4, 0.28 * ink);
        for (center, width, turn) in [
            ([120., 560.], 22., 0.4),
            ([210., 610.], 16., -0.9),
            ([760. + dx, 250.], 18., 0.7),
            ([760. + dx, 430.], 20., -0.5),
            ([760. + dx, 620.], 16., 1.1),
        ] {
            cherry_petal(f, center, width, turn, 0.8 * ink);
        }
        for (i, (action, cn, en, _)) in ENTRIES.into_iter().enumerate() {
            let r = row(i);
            let y = r[1] - 4.;
            let tint = color(MUTED_GREEN, ink);
            // Top and bottom rules, with ROW_GAP of the panel showing between rows.
            f.rect([r[0] + dx, r[1], r[2], 1.], color([197, 207, 185], ink));
            f.rect(
                [r[0] + dx, r[1] + r[3] - 1., r[2], 1.],
                color([197, 207, 185], ink),
            );
            if i == 0 {
                for diameter in [31., 12., 3.] {
                    rounded_all_corners(
                        f,
                        [
                            802. + dx - diameter / 2.,
                            y + 39. - diameter / 2.,
                            diameter,
                            diameter,
                        ],
                        tint,
                        diameter / 2.,
                        1.4,
                    );
                }
            } else if matches!(action, Action::Open(View::CgGallery)) {
                let x = 786. + dx;
                f.rect([x, y + 27., 32., 1.], tint);
                f.rect([x, y + 27., 1., 23.], tint);
                f.rect([x, y + 50., 32., 1.], tint);
                f.rect([x + 32., y + 27., 1., 24.], tint);
                line(f, [x + 3., y + 46.], [x + 13., y + 36.], tint);
                line(f, [x + 13., y + 36.], [x + 22., y + 45.], tint);
            } else if matches!(action, Action::Open(View::Timeline)) {
                let x = 786. + dx;
                line(f, [x + 4., y + 44.], [x + 28., y + 44.], tint);
                line(f, [x + 12., y + 44.], [x + 22., y + 32.], tint);
                line(f, [x + 22., y + 32.], [x + 28., y + 32.], tint);
                for (cx, cy) in [(2., 44.), (30., 44.), (30., 32.)] {
                    rounded_all_corners(f, [x + cx - 2., y + cy - 2., 4., 4.], tint, 2., 1.2);
                }
            } else if matches!(action, Action::StartAfterStory) {
                let x = 791. + dx;
                line(f, [x, y + 25.], [x, y + 51.], tint);
                line(f, [x, y + 25.], [x + 23., y + 38.], tint);
                line(f, [x + 23., y + 38.], [x, y + 51.], tint);
            } else if matches!(action, Action::Open(View::Achievements)) {
                achievements::icon(f, "light", [785. + dx, y + 22., 34., 34.], tint);
            } else if matches!(action, Action::Open(View::LegacyImport)) {
                f.icon([783. + dx, y + 20., 38., 38.], UiIcon::ImportSaves, tint);
            } else {
                for side in [0., 1.] {
                    let left = 786. + dx + side * 15.;
                    for (a, b) in [
                        ([left, y + 27.], [left + 15., y + 28.]),
                        ([left, y + 46.], [left + 15., y + 47.]),
                        ([left, y + 27.], [left, y + 46.]),
                        ([left + 15., y + 28.], [left + 15., y + 47.]),
                    ] {
                        line(f, a, b, tint);
                    }
                }
            }
            let tx = 843. + dx + 4. * self.extras.scenery[i];
            if let Some(cn) = cn {
                ui_label(
                    f,
                    &format!("extras.cn{i}"),
                    cn,
                    [tx, y + 8., 300., 41.],
                    25.,
                    GREEN,
                    ink,
                );
                ui_label(
                    f,
                    &format!("extras.en{i}"),
                    en,
                    [tx, y + 40., 300., 23.],
                    18.,
                    MUTED_GREEN,
                    ink,
                );
            } else {
                let size = 32.;
                let height = size * 1.5;
                label(
                    f,
                    &format!("extras.title{i}"),
                    en,
                    [tx, r[1] + (r[3] - height) / 2., 300., height],
                    size,
                    ROMAN,
                    GREEN,
                    ink,
                );
            }
            line(f, [1200. + dx, y + 34.], [1205. + dx, y + 39.], tint);
            line(f, [1205. + dx, y + 39.], [1200. + dx, y + 44.], tint);
            if opening && t >= 1. {
                self.buttons.push(Button { rect: r, action });
            }
        }
        if opening && t >= 1. {
            self.buttons.push(Button {
                rect: [1112., 25., 149., 55.],
                action: Action::Back,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extras_text_stays_under_the_timeline_and_the_gallery() {
        for view in [View::Timeline, View::CgGallery] {
            let (mut ui, path) =
                super::super::tests::temporary_ui(&format!("extras-under-{view:?}"));
            ui.perform(Action::Jump("hill.question".into()));
            ui.settings.no_window_animation = true;
            ui.perform(Action::Open(View::Extras));
            ui.settings.no_window_animation = false;
            ui.perform(Action::Open(view));
            ui.tick_page(40);
            let frame = ui.frame();
            let end = frame
                .menu_underlay_end
                .unwrap_or_else(|| panic!("{view:?} keeps the extras page in its own layer"));
            assert!(
                frame.text[..end.1]
                    .iter()
                    .any(|text| text.id == "extras.heading"),
                "{view:?}"
            );
            assert!(
                frame.text[end.1..]
                    .iter()
                    .all(|text| !text.id.starts_with("extras.")),
                "{view:?}"
            );
            assert!(end.0 < frame.quads.len(), "{view:?}");
            std::fs::remove_dir_all(path).ok();
        }
    }
    #[test]
    fn extras_uses_a_single_centered_after_story_title_and_localized_ui_labels() {
        let (mut ui, directory) = super::super::tests::temporary_ui("extras-ui-font");
        ui.settings.no_window_animation = true;
        ui.font_preferences.ui = "Noto Sans CJK SC".into();
        ui.font_preferences.ui_size = 18;
        ui.perform(Action::Open(View::Extras));
        ui.extras.progress = 1.;
        let frame = ui.frame();
        let after = ui
            .buttons
            .iter()
            .find(|button| matches!(button.action, Action::StartAfterStory))
            .unwrap()
            .rect;
        let mut titles = frame
            .text
            .iter()
            .filter(|text| contains(after, (text.rect[0], text.rect[1])));
        let title = titles.next().unwrap();
        assert_eq!(title.value, "After Story");
        assert!(titles.next().is_none());
        assert_eq!(title.effective_size(&frame.fonts), title.size);
        assert_eq!(title.rect[1] + title.rect[3] / 2., after[1] + after[3] / 2.);
        let first = frame.text.iter().find(|text| text.id == "extras.cn0").unwrap();
        assert_eq!(title.rect[0], first.rect[0]);
        assert!(title.size > first.size);
        for text in frame.text.iter().filter(|text| {
            text.id.starts_with("extras.cn") || text.id.starts_with("extras.en") || text.id == "extras.back"
        }) {
            assert_eq!(text.font, crate::fonts::FontTarget::Ui);
            assert!((text.effective_size(&frame.fonts) - text.size * 0.9).abs() < 0.001,
                "{} must follow the UI size instead of a fixed design font", text.id);
        }
        let mut icon = Frame::default();
        icon.icon([0., 0., 38., 38.], UiIcon::ImportSaves, [1.; 4]);
        assert!(frame.quads.iter().any(|quad| quad.texture == icon.quads[0].texture && quad.uv == icon.quads[0].uv));
        assert!(ui.buttons.iter().any(|button| matches!(button.action, Action::Open(View::LegacyImport))));
        let _ = std::fs::remove_dir_all(directory);
    }
}
