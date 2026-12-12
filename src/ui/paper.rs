use super::{Action, Button, Frame, Rect, Ui};
use crate::{
    fonts::TITLE_MENU_FACE,
    render::{STAFF_ORNAMENTS_TEXTURE, TITLE_LIGHTS_TEXTURE, TextStyle},
};
use glyphon::Weight;

pub(super) const GREEN: [u8; 3] = [38, 72, 62];
pub(super) const MUTED_GREEN: [u8; 3] = [85, 108, 93];
pub(super) const INK: [u8; 4] = [GREEN[0], GREEN[1], GREEN[2], 255];
pub(super) const MUTED: [u8; 4] = [MUTED_GREEN[0], MUTED_GREEN[1], MUTED_GREEN[2], 255];
pub(super) const ACCENT: [u8; 4] = [11, 101, 83, 255];
pub(super) const SERIF: &str = "Noto Serif CJK SC";
pub(super) const ROMAN: &str = "EB Garamond";
pub(super) const RULE: [u8; 3] = [197, 207, 185];
pub(super) const GOLD: [u8; 3] = [181, 157, 105];
pub(super) use super::paper_layout::EXTRAS_EDGE;

pub(super) fn color(rgb: [u8; 3], alpha: f32) -> [f32; 4] {
    let [red, green, blue] = rgb.map(|value| {
        let channel = value as f32 / 255.;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    [red, green, blue, alpha]
}

pub(super) fn line(frame: &mut Frame, start: [f32; 2], end: [f32; 2], tint: [f32; 4]) {
    let horizontal = end[0] - start[0];
    let vertical = end[1] - start[1];
    frame.rect([start[0], start[1], horizontal.hypot(vertical), 1.4], tint);
    let quad = frame.quads.last_mut().unwrap();
    quad.rotation = vertical.atan2(horizontal);
    quad.pivot = start;
}

pub(super) fn rounded_all_corners(
    frame: &mut Frame,
    rect: Rect,
    tint: [f32; 4],
    radius: f32,
    border: f32,
) {
    frame.rect(rect, tint);
    let quad = frame.quads.last_mut().unwrap();
    quad.rounding = [radius, border];
    quad.shape = 4.;
}

pub(super) fn dandelion_seal(frame: &mut Frame, rect: Rect, alpha: f32) {
    ornament_disc(frame, rect, 2., alpha);
}

pub(super) fn ornament_ring(frame: &mut Frame, rect: Rect, alpha: f32) {
    ornament_disc(frame, rect, 518., alpha);
}

fn ornament_disc(frame: &mut Frame, rect: Rect, atlas_x: f32, alpha: f32) {
    frame.image(rect, STAFF_ORNAMENTS_TEXTURE, alpha);
    frame.quads.last_mut().unwrap().uv = [atlas_x / 1032., 2. / 576., 500. / 1032., 500. / 576.];
}

pub(super) fn cherry_petal(
    frame: &mut Frame,
    center: [f32; 2],
    width: f32,
    rotation: f32,
    alpha: f32,
) {
    let height = width * 60. / 96.;
    frame.image(
        [
            center[0] - width * 0.5,
            center[1] - height * 0.5,
            width,
            height,
        ],
        STAFF_ORNAMENTS_TEXTURE,
        alpha,
    );
    let petal = frame.quads.last_mut().unwrap();
    petal.uv = [2. / 1032., 515. / 576., 96. / 1032., 60. / 576.];
    petal.rotation = rotation;
    petal.pivot = center;
}

pub(super) fn title_light(frame: &mut Frame, rect: Rect, cell: usize, alpha: f32) {
    frame.image(rect, TITLE_LIGHTS_TEXTURE, alpha);
    let light = frame.quads.last_mut().unwrap();
    light.uv = [
        (cell % 4) as f32 * 0.25,
        (cell / 4) as f32 * 0.25,
        0.25,
        0.25,
    ];
    light.additive = true;
}

pub(super) fn marker(frame: &mut Frame, rail: Rect, count: usize, position: f32) {
    let width = rail[2] / count as f32;
    let center = rail[0] + (position + 0.5) * width;
    let baseline = rail[1] + rail[3] - 1.;
    frame.rect(
        [center - width * 0.35, baseline - 2., width * 0.7, 3.],
        color(GREEN, 1.),
    );
}

pub(super) fn slot_border(frame: &mut Frame, rect: Rect, selected: bool, hovered: bool) {
    let [left, top, width, height] = rect;
    let stroke = if selected {
        3.
    } else if hovered {
        2.
    } else {
        1.
    };
    let tint = color(
        if selected || hovered {
            GREEN
        } else {
            [145, 163, 140]
        },
        1.,
    );
    frame.rect([left, top, width, stroke], tint);
    frame.rect([left, top + height - stroke, width, stroke], tint);
    frame.rect([left, top, stroke, height], tint);
    frame.rect([left + width - stroke, top, stroke, height], tint);
    if selected {
        frame.rect([left + 12., top + height - 4., 34., 4.], color(GOLD, 1.));
    }
}

pub(super) fn surface(frame: &mut Frame, rect: Rect) {
    frame.horizontal_gradient(rect, color([228, 234, 216], 1.), color([250, 249, 239], 1.));
    frame.rect([rect[0], rect[1], 4., rect[3]], color([66, 91, 73], 1.));
    frame.rect([rect[0] + 5., rect[1], 1., rect[3]], color(GOLD, 1.));
}

fn luminance([r, g, b, _]: [f32; 4]) -> f32 {
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

/// Fill and the authored ink that stay readable together.
/// `rendered` is the color the label will actually be: the custom UI color when one
/// is set, otherwise the color this control authors. The renderer replaces UI text
/// with the custom color, so the fill has to contrast with that color, not with a
/// color we only hoped to draw.
pub(super) fn contrasting_selection(rendered: [u8; 3]) -> ([u8; 3], [u8; 4]) {
    const DARK: [u8; 3] = [40, 94, 78];
    const CREAM: [u8; 3] = [252, 255, 246];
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
        (CREAM, [25, 45, 39, 255])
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
    f.text(
        id,
        value,
        rect,
        size,
        [rgb[0], rgb[1], rgb[2], (alpha * 255.) as u8],
    );
    f.text.last_mut().unwrap().set_fixed_font(face);
}

pub(super) fn action_row(
    frame: &mut Frame,
    rect: Rect,
    focus: f32,
    selected: bool,
    custom: Option<[u8; 3]>,
) -> [u8; 4] {
    row(frame, rect, focus, 1.);
    if selected || custom.is_some_and(|rgb| luminance(color(rgb, 1.)) > 0.5) {
        let (fill, ink) = contrasting_selection(custom.unwrap_or([255; 3]));
        frame.rect(rect, color(fill, 1.));
        if selected {
            frame.rect([rect[0], rect[1] + 8., 3., rect[3] - 16.], color(GOLD, 1.));
        }
        ink
    } else {
        INK
    }
}

pub(super) fn row(frame: &mut Frame, rect: Rect, focus: f32, alpha: f32) {
    let [left, top, width, height] = rect;
    if focus > 0. {
        frame.rect(rect, color(GREEN, 0.08 * focus * alpha));
        frame.rect(
            [left, top + 8., 3., height - 16.],
            color(GREEN, focus * alpha),
        );
    }
    frame.rect([left, top, width, 1.], color(RULE, alpha));
    frame.rect([left, top + height - 1., width, 1.], color(RULE, alpha));
}

pub(super) fn heading(frame: &mut Frame, id: &str, english: &str, chinese: &str, rect: Rect) {
    let [left, top, width, _] = rect;
    frame.styled_text(
        format!("{id}.en"),
        english,
        [left, top, width, 58.],
        42.,
        INK,
        TextStyle::default(),
    );
    frame
        .text
        .last_mut()
        .unwrap()
        .set_fixed_font(TITLE_MENU_FACE);
    frame.styled_text(
        id,
        chinese,
        [left + 2., top + 58., width, 34.],
        22.,
        INK,
        TextStyle {
            weight: Weight::SEMIBOLD,
            ..Default::default()
        },
    );
    frame.rect([left + 190., top + 78., 46., 1.], color(GOLD, 1.));
}

impl Ui {
    pub(super) fn paper_scene(&self, frame: &mut Frame) {
        let (texture, uv) = self.menu_scene_art();
        if texture != 0 {
            frame.image([0., 0., 1280., 720.], texture, 1.);
            frame.quads.last_mut().unwrap().uv = uv;
        } else {
            frame.rect([0., 0., 1280., 720.], color([186, 198, 190], 1.));
        }
    }

    pub(super) fn paper_action(
        &mut self,
        frame: &mut Frame,
        id: &str,
        caption: &str,
        rect: Rect,
        action: Action,
        selected: bool,
    ) {
        let drawn_at = (frame.quads.len(), frame.text.len());
        let pointer = self.menu.local_point(false, self.cursor);
        let hovered = super::contains(rect, pointer);
        let custom = self.font_preferences.text_color(super::FontTarget::Ui);
        let focus = self.touch_emphasis(&action).max(f32::from(hovered));
        let ink = action_row(frame, rect, focus, selected, custom);
        let [left, top, width, height] = rect;
        frame.styled_text(
            id,
            caption,
            [left, top + (height - 32.) * 0.5, width, 32.],
            20.,
            ink,
            TextStyle {
                centered: true,
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        let scale = self.touch_press_scale(&action, width);
        super::touch::shrink_drawn(
            frame,
            drawn_at,
            [left + width * 0.5, top + height * 0.5],
            scale,
        );
        self.buttons.push(Button { rect, action });
    }

    pub(super) fn paper_back(&mut self, frame: &mut Frame, rect: Rect) {
        let [left, top, width, height] = rect;
        let tint = color([85, 108, 93], 1.);
        let middle = top + height * 0.5;
        line(frame, [left + 20., middle - 6.], [left + 14., middle], tint);
        line(frame, [left + 14., middle], [left + 20., middle + 6.], tint);
        frame.text(
            "paper_back",
            "返回",
            [left + 32., middle - 14., width - 36., 28.],
            17.,
            MUTED,
        );
        self.buttons.push(Button {
            rect,
            action: Action::Back,
        });
    }
}
