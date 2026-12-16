//! Interactive Switch controller guide for the settings page.
//!
//! Drawn in the settings page's own upstream-green keycap style: a
//! pale green card, the console centred with both Joy-Con attached
//! (white shells, dark bezel, black screen), keycap labels naming
//! every key and its current action, green leader lines from each
//! label to its key, and a top view of the console along the bottom
//! carrying the ZL / L / ZR / R shoulder keys. The console shapes
//! follow Parker's reference line art (trapezoid ZL/ZR domes, pill
//! −, bare + cross, SL/SR capsules on the outer Joy-Con edges,
//! capture square and HOME circle); everything is vector-drawn with
//! the settings page's quad/text primitives, no artwork embedded.
//!
//! Interaction is unchanged from the previous diagram: every physical
//! key pushes a hit rectangle on the console (or the top view), so the
//! settings focus system gives d-pad / confirm / touch for free;
//! landing focus on a key, or tapping it, selects it — the key, its
//! leader line and its label all highlight green — and the console
//! screen is the detail area (key, action, description, remap chips).
//! The live binding list on the right shows the 14 action rows and
//! stays in sync; every row is still clickable.
//!
//! Nothing here is cfg-gated: the tables and owner logic are
//! unit-tested on the desktop, and only the call site is horizon-only.
use super::settings_design::{INK, MUTED, color, line, rounded_all_corners};
use super::{Action, Button, Frame, Rect, Ui};
use crate::render::TextStyle;
use clannad_remake::gamepad::switch::{Action as PadAction, Button as PadButton};
use glyphon::Weight;

/// Upstream green family, matching the keyboard page's keycaps:
/// leader lines and label borders, the selection green, and the
/// three key states (bound dark, selected green, unbound pale).
const LEADER: [u8; 3] = [0x38, 0x7B, 0x5B];
const SELECTED: [u8; 3] = [0x28, 0x77, 0x5B];
const KEY_BOUND: [u8; 3] = [0x2B, 0x2F, 0x33];
const KEY_UNBOUND: [u8; 3] = [0xD9, 0xDF, 0xDA];
const LABEL_FILL: [u8; 3] = [0xF7, 0xFF, 0xF3];
const CARD_FILL: [u8; 3] = [0xF4, 0xFB, 0xEE];
const JOYCON: [u8; 3] = [0xF8, 0xF8, 0xFA];
const JOYCON_EDGE: [u8; 3] = [0x3A, 0x3F, 0x44];
const BEZEL: [u8; 3] = [0x34, 0x38, 0x3D];
const SCREEN: [u8; 3] = [0x0B, 0x0E, 0x11];

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Round,
    Capsule,
    Stick,
    DPad,
    /// The bare + cross, no base disc (reference front view).
    Plus,
    /// ZL / ZR trapezoid dome on the top view.
    Dome,
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
pub(super) struct GuideKey {
    pub button: PadButton,
    /// Hit rectangle (focus, touch, hover), on the drawn console.
    pub rect: Rect,
    /// Drawn shape; smaller than the hit rect for the + / − keys.
    draw: Rect,
    shape: Shape,
    label: &'static str,
}

const fn key(
    button: PadButton,
    rect: Rect,
    draw: Rect,
    shape: Shape,
    label: &'static str,
) -> GuideKey {
    GuideKey {
        button,
        rect,
        draw,
        shape,
        label,
    }
}

/// The 18 physical keys, inside the same card as before
/// ([114, 276, 1052, 330]). Front view: console [272, 342, 416, 164],
/// Joy-Con [272/623, 342, 65, 164], bezel [337, 342, 286, 164],
/// screen [355, 360, 250, 128] (the detail area). − is a pill centred
/// (317, 362), + a bare cross centred (643, 362), sticks Ø30 at
/// (304, 388) / (656, 435), d-pad group centred (304, 432) with 15.5
/// spacing, ABXY centred (656, 388) with 16 spacing, both Ø16.5 with
/// 20×20 hit rects, SL/SR vertical capsules on the outer edges. The
/// shoulder keys sit on the top view ([272, 532, 416, 15], as wide as
/// the front view): ZL/ZR domes above it, L/R pills inside it.
pub(super) const KEYS: [GuideKey; 18] = [
    key(
        PadButton::L,
        [282., 533., 58., 15.],
        [282., 535., 58., 12.],
        Shape::Capsule,
        "L",
    ),
    key(
        PadButton::R,
        [620., 533., 58., 15.],
        [620., 535., 58., 12.],
        Shape::Capsule,
        "R",
    ),
    key(
        PadButton::ZL,
        [282., 514., 58., 19.],
        [282., 516., 58., 17.],
        Shape::Dome,
        "ZL",
    ),
    key(
        PadButton::ZR,
        [620., 514., 58., 19.],
        [620., 516., 58., 17.],
        Shape::Dome,
        "ZR",
    ),
    key(
        PadButton::Minus,
        [306., 351., 22., 22.],
        [308., 358.5, 18., 7.],
        Shape::Capsule,
        "",
    ),
    key(
        PadButton::Plus,
        [632., 351., 22., 22.],
        [636., 355., 14., 14.],
        Shape::Plus,
        "",
    ),
    key(
        PadButton::LStick,
        [284., 368., 40., 40.],
        [289., 373., 30., 30.],
        Shape::Stick,
        "L",
    ),
    key(
        PadButton::DUp,
        [294., 406.5, 20., 20.],
        [295.75, 408.25, 16.5, 16.5],
        Shape::DPad,
        "↑",
    ),
    key(
        PadButton::DDown,
        [294., 437.5, 20., 20.],
        [295.75, 439.25, 16.5, 16.5],
        Shape::DPad,
        "↓",
    ),
    key(
        PadButton::DLeft,
        [278.5, 422., 20., 20.],
        [280.25, 423.75, 16.5, 16.5],
        Shape::DPad,
        "←",
    ),
    key(
        PadButton::DRight,
        [309.5, 422., 20., 20.],
        [311.25, 423.75, 16.5, 16.5],
        Shape::DPad,
        "→",
    ),
    key(
        PadButton::X,
        [646., 362., 20., 20.],
        [647.75, 363.75, 16.5, 16.5],
        Shape::Round,
        "X",
    ),
    key(
        PadButton::A,
        [662., 378., 20., 20.],
        [663.75, 379.75, 16.5, 16.5],
        Shape::Round,
        "A",
    ),
    key(
        PadButton::B,
        [646., 394., 20., 20.],
        [647.75, 395.75, 16.5, 16.5],
        Shape::Round,
        "B",
    ),
    key(
        PadButton::Y,
        [630., 378., 20., 20.],
        [631.75, 379.75, 16.5, 16.5],
        Shape::Round,
        "Y",
    ),
    key(
        PadButton::RStick,
        [636., 415., 40., 40.],
        [641., 420., 30., 30.],
        Shape::Stick,
        "R",
    ),
    key(
        PadButton::SL,
        [257., 450., 18., 48.],
        [266., 452., 7., 44.],
        Shape::Capsule,
        "",
    ),
    key(
        PadButton::SR,
        [685., 450., 18., 48.],
        [687., 452., 7., 44.],
        Shape::Capsule,
        "",
    ),
];

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
#[derive(Clone, Copy, PartialEq)]
enum LabelKind {
    /// One physical key; the label names it and its current action.
    Key(PadButton),
    /// The four direction buttons share one label; it names the
    /// selected direction when one is picked.
    DPad,
    /// The touch screen: named for completeness, not a key.
    Touch,
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
struct GuideLabel {
    kind: LabelKind,
    rect: Rect,
    /// Leader line from the label's edge to the key, straight except
    /// Y's tightened elbow; the last point is the anchor dot.
    leader: &'static [[f32; 2]],
}

const fn guide_label(kind: LabelKind, rect: Rect, leader: &'static [[f32; 2]]) -> GuideLabel {
    GuideLabel { kind, rect, leader }
}

/// The keycap labels around the console, all 108×22: − / 触摸屏 / +
/// along the top (centres x 317/480/643, y 310), 左摇杆 / 方向按钮 /
/// SL down the left (x 132, centres y 388/432/474), X / A / B / Y /
/// 右摇杆 / SR down the right (x 720, centres y 360 step 22), and
/// ZL / L / ZR / R flanking the top view (centres y 522/542).
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
const LABELS: [GuideLabel; 16] = [
    guide_label(
        LabelKind::Key(PadButton::Minus),
        [263., 299., 108., 22.],
        &[[317., 321.], [317., 355.]],
    ),
    guide_label(
        LabelKind::Touch,
        [426., 299., 108., 22.],
        &[[480., 321.], [480., 357.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::Plus),
        [589., 299., 108., 22.],
        &[[643., 321.], [643., 352.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::LStick),
        [132., 377., 108., 22.],
        &[[240., 388.], [286., 388.]],
    ),
    guide_label(
        LabelKind::DPad,
        [132., 421., 108., 22.],
        &[[240., 432.], [277., 432.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::SL),
        [132., 463., 108., 22.],
        &[[240., 474.], [263., 474.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::X),
        [720., 349., 108., 22.],
        &[[720., 360.], [664., 367.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::A),
        [720., 371., 108., 22.],
        &[[720., 382.], [683., 386.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::B),
        [720., 393., 108., 22.],
        &[[720., 404.], [667., 404.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::Y),
        [720., 415., 108., 22.],
        &[
            [720., 426.],
            [696., 426.],
            [696., 415.],
            [649., 415.],
            [643., 397.],
        ],
    ),
    guide_label(
        LabelKind::Key(PadButton::RStick),
        [720., 437., 108., 22.],
        &[[720., 448.], [672., 440.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::SR),
        [720., 459., 108., 22.],
        &[[720., 470.], [697., 472.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::ZL),
        [132., 511., 108., 22.],
        &[[240., 522.], [279., 522.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::L),
        [132., 531., 108., 22.],
        &[[240., 542.], [279., 541.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::ZR),
        [720., 511., 108., 22.],
        &[[720., 522.], [681., 522.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::R),
        [720., 531., 108., 22.],
        &[[720., 542.], [681., 541.]],
    ),
];

/// Actions bound to one physical key. Two only for a tap + long-press
/// pair sharing a key (quick save / remap on − by default).
pub(super) fn owners(masks: &[u32; PadAction::ALL.len()], button: PadButton) -> Vec<PadAction> {
    PadAction::ALL
        .into_iter()
        .filter(|action| masks[*action as usize] & button.bit() != 0)
        .collect()
}

pub(super) fn bound(masks: &[u32; PadAction::ALL.len()], button: PadButton) -> bool {
    !owners(masks, button).is_empty()
}

/// The first guide key in a binding mask (list row -> diagram sync).
/// Stick-direction bits have no key on the diagram.
pub(super) fn first_guide_button(mask: u32) -> Option<PadButton> {
    KEYS.iter()
        .map(|key| key.button)
        .find(|button| mask & button.bit() != 0)
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn description(action: PadAction) -> &'static str {
    match action {
        PadAction::Confirm => "显示本句全文，再按一次进入下一句。",
        PadAction::Back => "返回上一层；剧情中打开暂停菜单。",
        PadAction::Menu => "打开暂停菜单，进行存读档和设置。",
        PadAction::HideUi => "暂时收起对话框，欣赏当前画面。",
        PadAction::Backlog => "翻看已经读过的对话。",
        PadAction::Rewind => "回到上一句对话。",
        PadAction::FastForward => "按住时快进，松开后恢复正常阅读。",
        PadAction::Auto => "按语音和文字长度自动推进故事。",
        PadAction::QuickSave => "短按将当前进度保存到快速存档位。",
        PadAction::Remap => "长按打开按键设置，自定义每个按键。",
        PadAction::Up => "菜单中上移；游戏中打开对话记录。",
        PadAction::Down => "菜单中下移；游戏中重听当前对白。",
        PadAction::Left => "菜单中左移；游戏中打开时间线。",
        PadAction::Right => "菜单中右移；游戏中开关快进。",
    }
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn short_name(action: PadAction) -> &'static str {
    match action {
        PadAction::Confirm => "确认",
        PadAction::Back => "返回",
        PadAction::Menu => "菜单",
        PadAction::HideUi => "隐藏",
        PadAction::Backlog => "记录",
        PadAction::Rewind => "回退",
        PadAction::FastForward => "快进",
        PadAction::Auto => "自动",
        PadAction::QuickSave => "快存",
        PadAction::Remap => "按键设置",
        PadAction::Up => "上",
        PadAction::Down => "下",
        PadAction::Left => "左",
        PadAction::Right => "右",
    }
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn key_name(button: PadButton) -> String {
    match button {
        PadButton::DUp | PadButton::DDown | PadButton::DLeft | PadButton::DRight => {
            button.label().to_owned()
        }
        PadButton::LStick => "L 摇杆（按下）".into(),
        PadButton::RStick => "R 摇杆（按下）".into(),
        other => format!("{} 键", other.label()),
    }
}

/// The short name of a key, as printed on its label.
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn manual_name(button: PadButton) -> String {
    match button {
        PadButton::Minus => "−".into(),
        PadButton::Plus => "+".into(),
        PadButton::LStick => "左摇杆".into(),
        PadButton::RStick => "右摇杆".into(),
        other => other.label().to_owned(),
    }
}

/// Label text: key name plus its current action's short name (the
/// first owner when a key carries a tap + long-press pair; the screen
/// detail lists both). Unbound keys say so, so the page reads as a
/// complete guide even before anything is selected.
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn label_text(kind: LabelKind, masks: &[u32; PadAction::ALL.len()], selected: PadButton) -> String {
    let action = |button: PadButton| {
        owners(masks, button)
            .first()
            .map(|action| short_name(*action))
            .unwrap_or("未绑定")
    };
    match kind {
        LabelKind::Key(button) => format!("{} · {}", manual_name(button), action(button)),
        LabelKind::DPad => match selected {
            PadButton::DUp | PadButton::DDown | PadButton::DLeft | PadButton::DRight => {
                format!("{} · {}", selected.label(), action(selected))
            }
            _ => "方向按钮 · 移动".into(),
        },
        LabelKind::Touch => "触摸屏 · 点选".into(),
    }
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn label_selected(kind: LabelKind, selected: PadButton) -> bool {
    match kind {
        LabelKind::Key(button) => button == selected,
        LabelKind::DPad => matches!(
            selected,
            PadButton::DUp | PadButton::DDown | PadButton::DLeft | PadButton::DRight
        ),
        LabelKind::Touch => false,
    }
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn label_bound(kind: LabelKind, masks: &[u32; PadAction::ALL.len()]) -> bool {
    match kind {
        LabelKind::Key(button) => bound(masks, button),
        // The directions always move the focus, bound or not.
        LabelKind::DPad | LabelKind::Touch => true,
    }
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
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

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn circle(f: &mut Frame, rect: Rect, tint: [f32; 4], border: f32) {
    rounded_all_corners(f, rect, tint, rect[2] * 0.5, border);
}

/// One keycap label in the keyboard page's style: pale fill, green
/// border, a green bar down the left; the selected label deepens to
/// the selection green, an unbound key's label dims.
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn keycap_label(f: &mut Frame, id: String, text: &str, rect: Rect, selected: bool, is_bound: bool) {
    let [x, y, w, h] = rect;
    let fill = if selected {
        color(SELECTED, 0.16)
    } else {
        color(LABEL_FILL, if is_bound { 0.65 } else { 0.32 })
    };
    rounded_all_corners(f, rect, fill, 5., 0.);
    rounded_all_corners(
        f,
        rect,
        color(
            if selected { SELECTED } else { LEADER },
            if selected {
                0.95
            } else if is_bound {
                0.6
            } else {
                0.3
            },
        ),
        5.,
        if selected { 1.4 } else { 0.9 },
    );
    rounded_all_corners(
        f,
        [x + 5., y + 5., 3., h - 10.],
        color(
            if selected { SELECTED } else { LEADER },
            if is_bound || selected { 0.9 } else { 0.35 },
        ),
        1.5,
        0.,
    );
    f.styled_text(
        id,
        text,
        [x + 10., y + (h - 18.) * 0.5, w - 14., 18.],
        12.,
        if is_bound || selected {
            INK
        } else {
            [70, 105, 85, 165]
        },
        TextStyle {
            centered: true,
            weight: if selected || is_bound {
                Weight::SEMIBOLD
            } else {
                Weight::NORMAL
            },
            ..Default::default()
        },
    );
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
impl Ui {
    pub(super) fn draw_switch_guide(&mut self, f: &mut Frame) {
        // The guide card, in the keyboard page's pale green.
        rounded_all_corners(
            f,
            [114., 276., 1052., 330.],
            color(CARD_FILL, 0.32),
            14.,
            0.,
        );
        rounded_all_corners(f, [114., 276., 1052., 330.], color(LEADER, 0.35), 14., 1.);

        // D-pad focus landing on a key selects it (the detail follows
        // without a confirm press, and stays when focus moves on to the
        // list); touch selects through Action::SwitchButton. No hover:
        // the Switch has no pointer, and a stale touch cursor would
        // fight the focus.
        if let Some(rect) = self.panel.focus
            && let Some(key) = KEYS
                .iter()
                .find(|key| key.rect.iter().zip(rect).all(|(a, b)| (a - b).abs() < 0.01))
        {
            self.switch_selected = key.button;
        }
        let selected = self.switch_selected;
        let selected_owners = owners(&self.switch_masks, selected);

        // Small caption over the diagram; the binding list keeps the
        // right side, headed like the keyboard page's columns.
        f.styled_text(
            "switch_guide_title",
            "基本操作",
            [132., 284., 72., 20.],
            13.5,
            INK,
            TextStyle {
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        f.styled_text(
            "switch_guide_caption",
            "Switch 手柄",
            [196., 285., 110., 20.],
            12.,
            MUTED,
            TextStyle::default(),
        );
        f.text(
            "switch_list_action_column",
            "操作",
            [858., 283., 80., 18.],
            12.,
            MUTED,
        );
        f.styled_text(
            "switch_list_key_column",
            "键位",
            [1098., 283., 44., 18.],
            12.,
            MUTED,
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );

        // Console body: white Joy-Con with the inner corners squared
        // off against the dark bezel, black screen inside it.
        for (rect, inner_x) in [
            ([272., 342., 65., 164.], 315.),
            ([623., 342., 65., 164.], 623.),
        ] {
            rounded_all_corners(f, rect, color(JOYCON, 0.97), 26., 0.);
            // Square the two inner corners with same-colour rects.
            f.rect([inner_x, 342., 22., 30.], color(JOYCON, 0.97));
            f.rect([inner_x, 476., 22., 30.], color(JOYCON, 0.97));
            rounded_all_corners(f, rect, color(JOYCON_EDGE, 0.6), 26., 1.2);
            // Cover the inner outline the rounded border just drew,
            // then restore the top/bottom edges up to the bezel seam.
            f.rect([inner_x, 342., 22., 30.], color(JOYCON, 0.97));
            f.rect([inner_x, 476., 22., 30.], color(JOYCON, 0.97));
            let edge = color(JOYCON_EDGE, 0.6);
            if inner_x > 400. {
                f.rect([623., 372., 1.2, 104.], color(JOYCON, 0.97));
                line(f, [623., 342.6], [662., 342.6], edge);
                line(f, [623., 505.4], [662., 505.4], edge);
            } else {
                f.rect([335.8, 372., 1.2, 104.], color(JOYCON, 0.97));
                line(f, [298., 342.6], [337., 342.6], edge);
                line(f, [298., 505.4], [337., 505.4], edge);
            }
        }
        rounded_all_corners(f, [337., 342., 286., 164.], color(BEZEL, 0.98), 6., 0.);
        rounded_all_corners(
            f,
            [337., 342., 286., 164.],
            color(JOYCON_EDGE, 0.6),
            6.,
            1.1,
        );
        rounded_all_corners(f, [355., 360., 250., 128.], color(SCREEN, 1.), 4., 0.);
        rounded_all_corners(f, [355., 360., 250., 128.], color([0, 0, 0], 0.55), 4., 1.);

        // Shoulder arc strips along the Joy-Con top outer corners,
        // the capture square and the HOME circle: reference
        // decoration, not keys.
        let decor = color(JOYCON_EDGE, 0.5);
        for x in [276., 627.] {
            rounded_all_corners(f, [x, 346., 57., 20.], decor, 10., 1.1);
            f.rect([x, 356., 57., 12.], color(JOYCON, 0.97));
        }
        rounded_all_corners(f, [297., 471., 14., 14.], decor, 3., 1.1);
        circle(f, [301., 475., 6., 6.], decor, 1.);
        circle(f, [648.5, 470.5, 15., 15.], decor, 1.1);
        // Tiny house inside the HOME circle.
        line(f, [652., 478.], [656., 474.5], decor);
        line(f, [656., 474.5], [660., 478.], decor);
        line(f, [653., 477.5], [653., 481.5], decor);
        line(f, [659., 477.5], [659., 481.5], decor);
        line(f, [653., 481.5], [659., 481.5], decor);

        // Top view of the console along the bottom, as wide as the
        // front view: the shoulder keys sit at its ends (drawn with
        // the other keys below), vent / GAME CARD / power / volume
        // marks stay low-alpha decoration.
        rounded_all_corners(f, [272., 532., 416., 15.], color(JOYCON, 0.97), 7., 0.);
        rounded_all_corners(f, [272., 532., 416., 15.], color(JOYCON_EDGE, 0.6), 7., 1.1);
        let faint = color(JOYCON_EDGE, 0.35);
        circle(f, [364., 535., 9., 9.], faint, 1.);
        circle(f, [367.5, 538.5, 2., 2.], faint, 0.);
        rounded_all_corners(f, [384., 536., 36., 7.], faint, 3.5, 1.);
        f.styled_text(
            "switch_topview_volume",
            "−  +",
            [384., 534.5, 36., 10.],
            7.,
            [58, 63, 68, 110],
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );
        for i in 0..4 {
            rounded_all_corners(
                f,
                [448. + i as f32 * 15., 536.5, 11., 6.],
                color(JOYCON_EDGE, 0.4),
                2.,
                0.,
            );
        }
        circle(f, [526., 537., 5., 5.], faint, 1.);
        rounded_all_corners(f, [544., 534.5, 64., 10.], faint, 3., 1.);
        f.styled_text(
            "switch_topview_gamecard",
            "GAME CARD",
            [544., 535., 64., 9.],
            6.5,
            [58, 63, 68, 110],
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );

        // Leader lines under the keys and labels, over the console.
        for guide in &LABELS {
            let is_selected = label_selected(guide.kind, selected);
            let is_bound = label_bound(guide.kind, &self.switch_masks);
            let tint = if is_selected {
                color(SELECTED, 0.95)
            } else {
                color(LEADER, if is_bound { 0.55 } else { 0.28 })
            };
            for pair in guide.leader.windows(2) {
                line(f, pair[0], pair[1], tint);
                if is_selected {
                    // Thicken the selected leader with a parallel pass.
                    line(
                        f,
                        [pair[0][0], pair[0][1] + 1.6],
                        [pair[1][0], pair[1][1] + 1.6],
                        tint,
                    );
                }
            }
            let [ax, ay] = *guide.leader.last().unwrap();
            let r = if is_selected { 3.4 } else { 2.4 };
            circle(f, [ax - r, ay - r, r * 2., r * 2.], tint, 0.);
        }

        // The physical keys in the keycap three states: bound dark
        // with pale lettering, selected green with an outer ring,
        // unbound pale with dark lettering.
        for key in &KEYS {
            let is_selected = key.button == selected;
            let is_bound = bound(&self.switch_masks, key.button);
            let fill = if is_selected {
                color(SELECTED, 1.)
            } else if is_bound {
                color(KEY_BOUND, 0.96)
            } else {
                color(KEY_UNBOUND, 0.95)
            };
            let [dx, dy, dw, dh] = key.draw;
            if is_selected {
                let ring = [dx - 2.5, dy - 2.5, dw + 5., dh + 5.];
                let radius = match key.shape {
                    Shape::Capsule => (dh + 5.) * 0.5,
                    Shape::Dome => 9.,
                    Shape::DPad => 8.,
                    _ => (dw + 5.) * 0.5,
                };
                rounded_all_corners(f, ring, color(SELECTED, 0.75), radius, 1.6);
            }
            match key.shape {
                Shape::Round | Shape::DPad => circle(f, key.draw, fill, 0.),
                Shape::Capsule => rounded_all_corners(f, key.draw, fill, dw.min(dh) * 0.5, 0.),
                Shape::Dome => {
                    // Trapezoid dome from stacked rounded bars,
                    // narrower at the top like the reference.
                    rounded_all_corners(f, [dx + 9., dy, dw - 18., 9.], fill, 4.5, 0.);
                    rounded_all_corners(f, [dx + 4., dy + 5., dw - 8., 8.], fill, 4., 0.);
                    rounded_all_corners(f, [dx, dy + 10., dw, dh - 10.], fill, 3.5, 0.);
                }
                Shape::Plus => {
                    let arm = 4.5;
                    rounded_all_corners(
                        f,
                        [dx, dy + (dh - arm) * 0.5, dw, arm],
                        fill,
                        arm * 0.5,
                        0.,
                    );
                    rounded_all_corners(
                        f,
                        [dx + (dw - arm) * 0.5, dy, arm, dh],
                        fill,
                        arm * 0.5,
                        0.,
                    );
                }
                Shape::Stick => {
                    circle(f, key.draw, fill, 0.);
                    // Double ring and a dished centre.
                    let ring_tint = if is_bound || is_selected {
                        color([247, 255, 243], 0.45)
                    } else {
                        color(LEADER, 0.45)
                    };
                    circle(f, [dx + 3., dy + 3., dw - 6., dh - 6.], ring_tint, 1.1);
                    let dish = if is_selected {
                        color([52, 140, 108], 1.)
                    } else if is_bound {
                        color([58, 63, 68], 1.)
                    } else {
                        color([196, 205, 198], 1.)
                    };
                    circle(f, [dx + 7., dy + 7., dw - 14., dh - 14.], dish, 0.);
                    circle(f, [dx + 7., dy + 7., dw - 14., dh - 14.], ring_tint, 1.);
                }
            }
            if !is_bound && !is_selected && key.shape != Shape::Stick && key.shape != Shape::Plus {
                // Keycap outline on the pale unbound keys.
                let radius = match key.shape {
                    Shape::Capsule => dw.min(dh) * 0.5,
                    Shape::Dome => 7.,
                    _ => dw * 0.5,
                };
                rounded_all_corners(f, key.draw, color(LEADER, 0.4), radius, 0.9);
            }
            if !key.label.is_empty() {
                let size = match key.shape {
                    Shape::Capsule | Shape::Dome => 9.,
                    Shape::DPad => 9.5,
                    Shape::Stick => 10.,
                    _ => 10.5,
                };
                f.styled_text(
                    format!("switch_key_{}", key.button.name()),
                    key.label,
                    [dx, dy + (dh - size * 1.5) * 0.5, dw, size * 1.5],
                    size,
                    if is_bound || is_selected {
                        [247, 255, 243, 255]
                    } else {
                        INK
                    },
                    TextStyle {
                        centered: true,
                        weight: if is_bound || is_selected {
                            Weight::BOLD
                        } else {
                            Weight::NORMAL
                        },
                        ..Default::default()
                    },
                );
            }
            self.buttons.push(Button {
                rect: key.rect,
                action: Action::SwitchButton(key.button),
            });
        }

        // The keycap labels, over their leader lines.
        for (index, guide) in LABELS.iter().enumerate() {
            keycap_label(
                f,
                format!("switch_label_{index}"),
                &label_text(guide.kind, &self.switch_masks, selected),
                guide.rect,
                label_selected(guide.kind, selected),
                label_bound(guide.kind, &self.switch_masks),
            );
        }

        // Detail area lit up inside the black screen
        // ([355, 360, 250, 128], 14px padding).
        f.styled_text(
            "switch_detail_mark",
            "✦",
            [369., 369., 16., 24.],
            15.,
            [168, 216, 190, 255],
            TextStyle::default(),
        );
        f.styled_text(
            "switch_detail_key",
            key_name(selected),
            [387., 367., 204., 26.],
            17.,
            [247, 255, 243, 255],
            TextStyle {
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        if selected_owners.is_empty() {
            f.styled_text(
                "switch_detail_action",
                "未绑定",
                [369., 397., 222., 20.],
                13.5,
                [168, 216, 190, 255],
                TextStyle {
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            let note = match selected {
                PadButton::LStick | PadButton::RStick => {
                    "摇杆方向用于菜单移动与列表滚动，按下可另行分配功能。"
                }
                PadButton::SL | PadButton::SR => "单 Joy-Con 横握时使用，也可分配功能。",
                _ => "这个按键还没有功能，可在按键设置里分配。",
            };
            f.text(
                "switch_detail_description",
                note,
                [369., 419., 222., 36.],
                12.,
                [222, 232, 224, 255],
            );
            self.switch_chip(f, "打开按键设置", 369., Action::SwitchRemap(None));
        } else {
            let titles: Vec<_> = selected_owners.iter().map(|a| a.title()).collect();
            f.styled_text(
                "switch_detail_action",
                titles.join(" / "),
                [369., 397., 222., 20.],
                13.5,
                [168, 216, 190, 255],
                TextStyle {
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            let notes: Vec<_> = selected_owners.iter().map(|a| description(*a)).collect();
            f.text(
                "switch_detail_description",
                notes.join(""),
                [369., 419., 222., 36.],
                12.,
                [222, 232, 224, 255],
            );
            let mut x = 369.;
            for action in &selected_owners {
                x += self.switch_chip(
                    f,
                    &format!("改绑·{}", short_name(*action)),
                    x,
                    Action::SwitchRemap(Some(*action)),
                ) + 8.;
            }
        }

        // Legend and hint under the top view, like the keyboard page.
        for (i, (x, caption, fill)) in [
            (132., "当前按键", color(SELECTED, 1.)),
            (224., "已绑定", color(KEY_BOUND, 0.96)),
            (316., "未绑定", color(KEY_UNBOUND, 0.95)),
        ]
        .into_iter()
        .enumerate()
        {
            let swatch = [x, 583., 10., 10.];
            rounded_all_corners(f, swatch, fill, 2., 0.);
            rounded_all_corners(f, swatch, color(LEADER, 0.45), 2., 1.);
            f.text(
                format!("switch_legend{i}"),
                caption,
                [x + 15., 578., 62., 20.],
                12.,
                MUTED,
            );
        }
        f.styled_text(
            "switch_guide_hint",
            "十字键移动焦点，确认键选择；长按 − 打开按键设置",
            [420., 578., 408., 20.],
            12.,
            MUTED,
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );

        // Live binding list on the right, slimmed to the 14 action
        // rows (the overlay's preset/layout/option rows stay in the
        // overlay). Row indices keep their overlay numbering —
        // action rows are 2..16 — so owner highlighting and
        // Action::SwitchRow still line up with the overlay. The
        // selected key's owner rows highlight, and every row is
        // clickable (action rows select the bound key on the
        // diagram, or open the overlay when unbound).
        let rows = if self.switch_bindings.is_empty() {
            vec![("按键设置".to_owned(), "长按 − 打开".to_owned(), false)]
        } else {
            self.switch_bindings.clone()
        };
        let owner_rows: Vec<usize> = selected_owners.iter().map(|a| 2 + *a as usize).collect();
        let shown: Vec<usize> = if rows.len() > PadAction::ALL.len() {
            (2..2 + PadAction::ALL.len()).collect()
        } else {
            (0..rows.len()).collect()
        };
        for (slot, index) in shown.into_iter().enumerate() {
            let (name, value, _) = &rows[index];
            let y = 301. + slot as f32 * 21.5;
            let rect = [846., y, 304., 20.];
            let is_owner = owner_rows.contains(&index);
            if is_owner {
                rounded_all_corners(f, rect, color(SELECTED, 0.14), 5., 0.);
                f.rect([846., y + 3., 2., 14.], color(SELECTED, 0.95));
            }
            label(
                f,
                &format!("switch_binding_{index}"),
                name,
                [858., y + 1., 160., 18.],
                12.5,
                is_owner,
            );
            // The bound keys as an upstream keycap chip.
            let unset = value.contains("未设置");
            let text_width: f32 = value
                .chars()
                .map(|c| if c.is_ascii() { 7.5 } else { 12. })
                .sum();
            let chip_w = (text_width + 18.).clamp(36., 132.);
            let chip = [1142. - chip_w, y + 1., chip_w, 18.];
            rounded_all_corners(
                f,
                chip,
                color(
                    LABEL_FILL,
                    if is_owner {
                        0.85
                    } else if unset {
                        0.3
                    } else {
                        0.65
                    },
                ),
                5.,
                0.,
            );
            rounded_all_corners(
                f,
                chip,
                color(LEADER, if unset { 0.3 } else { 0.55 }),
                5.,
                0.9,
            );
            f.styled_text(
                format!("switch_binding_value_{index}"),
                value,
                [chip[0], y + 2., chip_w, 16.],
                11.5,
                if unset { [70, 105, 85, 165] } else { INK },
                TextStyle {
                    centered: true,
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            self.buttons.push(Button {
                rect,
                action: Action::SwitchRow(index),
            });
        }
    }

    /// A remap chip in the screen detail area; returns its width.
    fn switch_chip(&mut self, f: &mut Frame, text: &str, x: f32, action: Action) -> f32 {
        let width = text.chars().count() as f32 * 12. + 20.;
        let rect = [x, 458., width, 24.];
        rounded_all_corners(f, rect, color(SELECTED, 0.95), 12., 0.);
        f.styled_text(
            format!("switch_chip_{text}"),
            text,
            [x, 461., width, 18.],
            12.,
            [247, 255, 243, 255],
            TextStyle {
                centered: true,
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        self.buttons.push(Button { rect, action });
        width
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clannad_remake::gamepad::switch::Config;

    #[test]
    fn guide_table_covers_the_18_physical_keys_once() {
        assert_eq!(KEYS.len(), 18);
        let mut seen = Vec::new();
        for key in &KEYS {
            assert!(!seen.contains(&key.button), "{:?} twice", key.button);
            seen.push(key.button);
            // Every key sits on the card, with a usable hit target.
            assert!(key.rect[0] >= 114. && key.rect[1] >= 276.);
            assert!(key.rect[0] + key.rect[2] <= 114. + 1052.);
            assert!(key.rect[1] + key.rect[3] <= 276. + 330.);
            assert!(key.rect[2] >= 18. && key.rect[3] >= 14.);
        }
        // The only physical buttons without a key are the stick directions.
        for button in PadButton::ALL {
            let on_guide = seen.contains(&button);
            let nav = matches!(
                button,
                PadButton::NavUp | PadButton::NavDown | PadButton::NavLeft | PadButton::NavRight
            );
            assert_eq!(on_guide, !nav, "{button:?}");
        }
    }

    #[test]
    fn every_key_has_a_manual_label() {
        // Each physical key is named by exactly one label, except the
        // four direction buttons, which share the 方向按钮 label.
        for key in &KEYS {
            let named = LABELS
                .iter()
                .filter(|guide| match guide.kind {
                    LabelKind::Key(button) => button == key.button,
                    LabelKind::DPad => matches!(
                        key.button,
                        PadButton::DUp | PadButton::DDown | PadButton::DLeft | PadButton::DRight
                    ),
                    LabelKind::Touch => false,
                })
                .count();
            assert_eq!(named, 1, "{:?}", key.button);
        }
        for guide in &LABELS {
            // Labels and their leader anchors stay on the card.
            assert!(guide.rect[0] >= 114. && guide.rect[1] >= 276.);
            assert!(guide.rect[0] + guide.rect[2] <= 114. + 1052.);
            assert!(guide.rect[1] + guide.rect[3] <= 276. + 330.);
            assert!(guide.leader.len() >= 2);
        }
    }

    #[test]
    fn label_text_names_the_key_and_its_action() {
        let cfg = Config::default();
        assert_eq!(
            label_text(LabelKind::Key(PadButton::A), &cfg.bindings, PadButton::A),
            "A · 确认"
        );
        assert_eq!(
            label_text(LabelKind::Key(PadButton::ZR), &cfg.bindings, PadButton::A),
            "ZR · 快进"
        );
        assert_eq!(
            label_text(LabelKind::Key(PadButton::SL), &cfg.bindings, PadButton::A),
            "SL · 未绑定"
        );
        assert_eq!(
            label_text(LabelKind::DPad, &cfg.bindings, PadButton::A),
            "方向按钮 · 移动"
        );
        assert_eq!(
            label_text(LabelKind::DPad, &cfg.bindings, PadButton::DUp),
            "十字↑ · 上"
        );
    }

    #[test]
    fn owners_follow_the_live_binding_masks() {
        let cfg = Config::default();
        assert_eq!(owners(&cfg.bindings, PadButton::A), [PadAction::Confirm]);
        assert_eq!(
            owners(&cfg.bindings, PadButton::Minus),
            [PadAction::QuickSave, PadAction::Remap]
        );
        assert_eq!(owners(&cfg.bindings, PadButton::DUp), [PadAction::Up]);
        assert!(owners(&cfg.bindings, PadButton::SL).is_empty());
        assert!(bound(&cfg.bindings, PadButton::ZR));
        assert!(!bound(&cfg.bindings, PadButton::LStick));
        // A remap moves the owner; the diagram follows the masks alone.
        let mut cfg = cfg;
        cfg.bind(PadAction::Auto, PadButton::SL, false).unwrap();
        assert_eq!(owners(&cfg.bindings, PadButton::SL), [PadAction::Auto]);
        assert!(owners(&cfg.bindings, PadButton::Y).is_empty());
    }

    #[test]
    fn first_guide_button_skips_stick_directions() {
        let cfg = Config::default();
        assert_eq!(
            first_guide_button(cfg.binding(PadAction::Up)),
            Some(PadButton::DUp)
        );
        assert_eq!(
            first_guide_button(cfg.binding(PadAction::FastForward)),
            Some(PadButton::R)
        );
        assert_eq!(first_guide_button(PadButton::NavUp.bit()), None);
        assert_eq!(first_guide_button(0), None);
    }
}
