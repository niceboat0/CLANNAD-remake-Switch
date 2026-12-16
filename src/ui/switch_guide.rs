//! Interactive Switch controller guide for the settings page.
//!
//! Drawn like a printed manual page (the reference Parker supplied):
//! a pink title bar with a black 「基本操作」 segment, the console
//! centred with both Joy-Con attached, black labels with blue end caps
//! naming every key and its current action, blue leader lines from
//! each label to its key, and a top view of the console along the
//! bottom carrying the ZL / L / ZR / R shoulder keys. Everything is
//! vector-drawn with the settings page's quad/text primitives; no
//! artwork and no trademark lettering beyond the plain
//! 「Nintendo Switch」 caption.
//!
//! Interaction is unchanged from the previous diagram: every physical
//! key pushes a hit rectangle on the console (or the top view), so the
//! settings focus system gives d-pad / confirm / touch for free;
//! landing focus on a key, or tapping it, selects it — the key, its
//! leader line and its manual label all highlight pink — and the
//! console screen is the detail area (key, action, description, remap
//! chips). The live binding list on the right stays in sync and every
//! row is still clickable.
//!
//! Nothing here is cfg-gated: the tables and owner logic are
//! unit-tested on the desktop, and only the call site is horizon-only.
use super::settings_design::{INK, MUTED, color, line, rounded_all_corners};
use super::{Action, Button, Frame, Rect, Ui};
use crate::render::TextStyle;
use clannad_remake::gamepad::switch::{Action as PadAction, Button as PadButton};
use glyphon::Weight;

/// Manual-page palette: royal blue label caps and leader lines, near
/// black label bodies and keys, sakura pink title bar and selection.
const BLUE: [u8; 3] = [38, 42, 180];
const BLACK: [u8; 3] = [18, 18, 24];
const PINK: [u8; 3] = [224, 84, 140];
const PAPER: [u8; 3] = [253, 250, 247];

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Round,
    Capsule,
    Stick,
    DPad,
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

/// The 18 physical keys on the manual page, inside the same card as
/// before ([114, 276, 1052, 330]). Front view: console
/// [272, 358, 416, 148], Joy-Con [272/612, 358, 76, 148], screen
/// [362, 372, 236, 112] (the detail area), −/+ at the Joy-Con inner
/// top corners, face cluster centred (650, 408), d-pad centred
/// (310, 460), sticks (310, 408) / (650, 468), SL/SR capsules along
/// the Joy-Con bottoms. The shoulder
/// keys sit on the top view strip ([300, 532, 360, 18]) below, ZL/ZR
/// on its top edge and L/R under it, as in the reference.
pub(super) const KEYS: [GuideKey; 18] = [
    key(
        PadButton::ZL,
        [302., 520., 62., 16.],
        [302., 522., 62., 14.],
        Shape::Capsule,
        "ZL",
    ),
    key(
        PadButton::L,
        [308., 536., 50., 16.],
        [308., 538., 50., 12.],
        Shape::Capsule,
        "L",
    ),
    key(
        PadButton::ZR,
        [596., 520., 62., 16.],
        [596., 522., 62., 14.],
        Shape::Capsule,
        "ZR",
    ),
    key(
        PadButton::R,
        [602., 536., 50., 16.],
        [602., 538., 50., 12.],
        Shape::Capsule,
        "R",
    ),
    key(
        PadButton::Minus,
        [323., 359., 26., 26.],
        [328., 364., 16., 16.],
        Shape::Round,
        "−",
    ),
    key(
        PadButton::Plus,
        [611., 359., 26., 26.],
        [616., 364., 16., 16.],
        Shape::Round,
        "+",
    ),
    key(
        PadButton::LStick,
        [290., 388., 40., 40.],
        [291., 389., 38., 38.],
        Shape::Stick,
        "L",
    ),
    key(
        PadButton::DUp,
        [301., 431., 18., 18.],
        [301., 431., 18., 18.],
        Shape::DPad,
        "↑",
    ),
    key(
        PadButton::DDown,
        [301., 471., 18., 18.],
        [301., 471., 18., 18.],
        Shape::DPad,
        "↓",
    ),
    key(
        PadButton::DLeft,
        [281., 451., 18., 18.],
        [281., 451., 18., 18.],
        Shape::DPad,
        "←",
    ),
    key(
        PadButton::DRight,
        [321., 451., 18., 18.],
        [321., 451., 18., 18.],
        Shape::DPad,
        "→",
    ),
    key(
        PadButton::X,
        [638., 372., 24., 24.],
        [639., 373., 22., 22.],
        Shape::Round,
        "X",
    ),
    key(
        PadButton::A,
        [662., 396., 24., 24.],
        [663., 397., 22., 22.],
        Shape::Round,
        "A",
    ),
    key(
        PadButton::B,
        [638., 420., 24., 24.],
        [639., 421., 22., 22.],
        Shape::Round,
        "B",
    ),
    key(
        PadButton::Y,
        [614., 396., 24., 24.],
        [615., 397., 22., 22.],
        Shape::Round,
        "Y",
    ),
    key(
        PadButton::RStick,
        [630., 448., 40., 40.],
        [631., 449., 38., 38.],
        Shape::Stick,
        "R",
    ),
    key(
        PadButton::SL,
        [284., 489., 52., 15.],
        [284., 490., 52., 12.],
        Shape::Capsule,
        "SL",
    ),
    key(
        PadButton::SR,
        [624., 489., 52., 15.],
        [624., 490., 52., 12.],
        Shape::Capsule,
        "SR",
    ),
];

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
#[derive(Clone, Copy, PartialEq)]
enum LabelKind {
    /// One physical key; the label names it and its current action.
    Key(PadButton),
    /// The four direction buttons share one manual label, as in the
    /// reference; it names the selected direction when one is picked.
    DPad,
    /// The touch screen: named for completeness, not a key.
    Touch,
}

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
struct GuideLabel {
    kind: LabelKind,
    rect: Rect,
    /// Leader line from the label's edge to the key, elbowed where the
    /// reference elbows (Y, L, R); the last point is the anchor dot.
    leader: &'static [[f32; 2]],
}

const fn guide_label(kind: LabelKind, rect: Rect, leader: &'static [[f32; 2]]) -> GuideLabel {
    GuideLabel { kind, rect, leader }
}

/// The manual labels around the console: − / 触摸屏 / + along the top,
/// 左摇杆 / 方向按钮 / SL down the left, X / A / B / Y / 右摇杆 / SR
/// down the right (the reference's order, leaders crossing to the face
/// cluster), and ZL / L / ZR / R flanking the top view at the bottom.
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
const LABELS: [GuideLabel; 16] = [
    guide_label(
        LabelKind::Key(PadButton::Minus),
        [281., 326., 110., 25.],
        &[[336., 351.], [336., 364.]],
    ),
    guide_label(
        LabelKind::Touch,
        [420., 326., 120., 25.],
        &[[480., 351.], [480., 372.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::Plus),
        [569., 326., 110., 25.],
        &[[624., 351.], [624., 364.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::LStick),
        [132., 396., 116., 24.],
        &[[248., 408.], [290., 408.]],
    ),
    guide_label(
        LabelKind::DPad,
        [132., 448., 116., 24.],
        &[[248., 460.], [280., 460.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::SL),
        [132., 484., 116., 24.],
        &[[248., 496.], [284., 496.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::X),
        [712., 372., 116., 21.],
        &[[712., 382.], [661., 384.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::A),
        [712., 395., 116., 21.],
        &[[712., 405.], [686., 408.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::B),
        [712., 418., 116., 21.],
        &[[712., 428.], [661., 432.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::Y),
        [712., 441., 116., 21.],
        &[
            [712., 451.],
            [692., 451.],
            [692., 446.],
            [634., 446.],
            [626., 420.],
        ],
    ),
    guide_label(
        LabelKind::Key(PadButton::RStick),
        [712., 464., 116., 21.],
        &[[712., 474.], [670., 468.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::SR),
        [712., 487., 116., 21.],
        &[[712., 497.], [676., 496.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::ZL),
        [132., 518., 116., 23.],
        &[[248., 529.], [302., 529.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::L),
        [132., 544., 116., 23.],
        &[[248., 555.], [272., 555.], [272., 544.], [308., 544.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::ZR),
        [712., 518., 116., 23.],
        &[[712., 529.], [658., 529.]],
    ),
    guide_label(
        LabelKind::Key(PadButton::R),
        [712., 544., 116., 23.],
        &[[712., 555.], [688., 555.], [688., 544.], [652., 544.]],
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

/// The manual name of a key, as printed on its label.
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn manual_name(button: PadButton) -> String {
    match button {
        PadButton::Minus => "−按键".into(),
        PadButton::Plus => "+按键".into(),
        PadButton::LStick => "左摇杆".into(),
        PadButton::RStick => "右摇杆".into(),
        other => format!("{}按键", other.label()),
    }
}

/// Label text: key name plus its current action's short name (the
/// first owner when a key carries a tap + long-press pair; the screen
/// detail lists both). Unbound keys say so, so the page reads as a
/// complete manual even before anything is selected.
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

/// One black manual label with blue end caps; the selected label
/// inverts to a pink cap and white body with dark text, and an
/// unbound key's label dims.
#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
fn manual_label(f: &mut Frame, id: String, text: &str, rect: Rect, selected: bool, is_bound: bool) {
    let [x, y, w, h] = rect;
    let cap = if selected {
        color(PINK, 1.)
    } else {
        color(BLUE, if is_bound { 1. } else { 0.45 })
    };
    rounded_all_corners(f, rect, cap, 4., 0.);
    let body = if selected {
        color([255, 255, 255], 1.)
    } else {
        color(BLACK, if is_bound { 1. } else { 0.72 })
    };
    rounded_all_corners(f, [x + 10., y + 2., w - 20., h - 4.], body, 3., 0.);
    if selected {
        rounded_all_corners(f, rect, color(PINK, 1.), 4., 1.6);
    }
    f.styled_text(
        id,
        text,
        [x + 8., y + (h - 18.75) * 0.5, w - 16., 18.75],
        12.5,
        if selected {
            [146, 32, 84, 255]
        } else if is_bound {
            [248, 249, 255, 255]
        } else {
            [190, 196, 220, 200]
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
        // The manual page itself: pale paper over the settings card.
        rounded_all_corners(f, [114., 276., 1052., 330.], color(PAPER, 0.82), 18., 0.);
        rounded_all_corners(
            f,
            [114., 276., 1052., 330.],
            color([232, 170, 196], 0.55),
            18.,
            1.,
        );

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

        // Pink title bar with the black 基本操作 segment, over the
        // manual area only; the binding list keeps the right side.
        rounded_all_corners(
            f,
            [130., 288., 700., 32.],
            color([248, 205, 222], 0.95),
            16.,
            0.,
        );
        rounded_all_corners(
            f,
            [130., 288., 700., 32.],
            color([224, 140, 175], 0.65),
            16.,
            1.,
        );
        rounded_all_corners(f, [130., 288., 184., 32.], color(BLACK, 1.), 16., 0.);
        // Square off the black segment's right end against the pink.
        f.rect([282., 288., 32., 32.], color(BLACK, 1.));
        f.styled_text(
            "switch_manual_title",
            "基本操作",
            [146., 290., 160., 28.],
            19.,
            [255, 255, 255, 255],
            TextStyle {
                weight: Weight::BOLD,
                ..Default::default()
            },
        );
        f.styled_text(
            "switch_manual_caption",
            "Nintendo Switch",
            [620., 293., 196., 22.],
            15.,
            [120, 52, 84, 255],
            TextStyle {
                centered: true,
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );

        // Console body: white Joy-Con, grey bezel, black screen.
        for rect in [[272., 358., 76., 148.], [612., 358., 76., 148.]] {
            rounded_all_corners(f, rect, color([248, 248, 250], 0.96), 26., 0.);
            rounded_all_corners(f, rect, color([84, 88, 108], 0.85), 26., 1.2);
        }
        rounded_all_corners(
            f,
            [348., 358., 264., 148.],
            color([64, 66, 76], 0.97),
            8.,
            0.,
        );
        rounded_all_corners(f, [362., 372., 236., 112.], color([8, 8, 14], 1.), 5., 0.);
        rounded_all_corners(f, [362., 372., 236., 112.], color(BLUE, 0.75), 5., 1.);
        // The reference rings the direction buttons in blue.
        circle(f, [280., 430., 60., 60.], color(BLUE, 0.8), 1.4);

        // Top view of the console along the bottom: a thin body with
        // the shoulder keys at its ends (drawn with the other keys
        // below) and vent / port marks in the middle.
        rounded_all_corners(
            f,
            [300., 532., 360., 18.],
            color([248, 248, 250], 0.96),
            9.,
            0.,
        );
        rounded_all_corners(
            f,
            [300., 532., 360., 18.],
            color([84, 88, 108], 0.85),
            9.,
            1.1,
        );
        for i in 0..5 {
            f.rect(
                [452. + i as f32 * 11., 538., 7., 6.],
                color([64, 66, 76], 0.8),
            );
        }
        f.rect([530., 539., 18., 4.], color([64, 66, 76], 0.8));
        circle(f, [416., 537., 8., 8.], color([64, 66, 76], 0.55), 1.);

        // Leader lines under the keys and labels, over the console.
        for guide in &LABELS {
            let is_selected = label_selected(guide.kind, selected);
            let is_bound = label_bound(guide.kind, &self.switch_masks);
            let tint = if is_selected {
                color(PINK, 1.)
            } else {
                color(BLUE, if is_bound { 0.9 } else { 0.4 })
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
            let r = if is_selected { 3.6 } else { 2.6 };
            circle(f, [ax - r, ay - r, r * 2., r * 2.], tint, 0.);
        }

        // The physical keys: black like the reference, dim when
        // unbound, pink when selected.
        for key in &KEYS {
            let is_selected = key.button == selected;
            let is_bound = bound(&self.switch_masks, key.button);
            let fill = if is_selected {
                color(PINK, 1.)
            } else {
                color(BLACK, if is_bound { 0.92 } else { 0.38 })
            };
            match key.shape {
                Shape::Round => circle(f, key.draw, fill, 0.),
                Shape::Capsule => rounded_all_corners(f, key.draw, fill, key.draw[3] * 0.5, 0.),
                Shape::DPad => rounded_all_corners(f, key.draw, fill, 5., 0.),
                Shape::Stick => {
                    circle(f, key.draw, fill, 0.);
                    let inner = [
                        key.draw[0] + 8.,
                        key.draw[1] + 8.,
                        key.draw[2] - 16.,
                        key.draw[3] - 16.,
                    ];
                    circle(
                        f,
                        inner,
                        color([255, 255, 255], if is_selected { 0.4 } else { 0.22 }),
                        0.,
                    );
                    circle(f, inner, color([255, 255, 255], 0.35), 1.);
                }
            }
            let size = match key.shape {
                Shape::Capsule => 9.5,
                Shape::DPad => 10.,
                _ => 11.5,
            };
            f.styled_text(
                format!("switch_key_{}", key.button.name()),
                key.label,
                [
                    key.draw[0],
                    key.draw[1] + (key.draw[3] - size * 1.5) * 0.5,
                    key.draw[2],
                    size * 1.5,
                ],
                size,
                if is_bound || is_selected {
                    [250, 250, 255, 255]
                } else {
                    [235, 238, 250, 170]
                },
                TextStyle {
                    centered: true,
                    weight: if is_bound {
                        Weight::BOLD
                    } else {
                        Weight::NORMAL
                    },
                    ..Default::default()
                },
            );
            self.buttons.push(Button {
                rect: key.rect,
                action: Action::SwitchButton(key.button),
            });
        }

        // The manual labels, over their leader lines.
        for (index, guide) in LABELS.iter().enumerate() {
            manual_label(
                f,
                format!("switch_label_{index}"),
                &label_text(guide.kind, &self.switch_masks, selected),
                guide.rect,
                label_selected(guide.kind, selected),
                label_bound(guide.kind, &self.switch_masks),
            );
        }

        // Detail area lit up inside the black screen.
        f.styled_text(
            "switch_detail_mark",
            "✦",
            [374., 378., 16., 21.],
            14.,
            [255, 183, 213, 255],
            TextStyle::default(),
        );
        f.styled_text(
            "switch_detail_key",
            key_name(selected),
            [392., 376., 194., 25.],
            16.5,
            [248, 249, 255, 255],
            TextStyle {
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        if selected_owners.is_empty() {
            f.styled_text(
                "switch_detail_action",
                "未绑定",
                [374., 401., 212., 20.],
                13.5,
                [255, 183, 213, 255],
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
                [374., 422., 212., 34.],
                11.5,
                [222, 226, 238, 255],
            );
            self.switch_chip(f, "打开按键设置", 374., Action::SwitchRemap(None));
        } else {
            let titles: Vec<_> = selected_owners.iter().map(|a| a.title()).collect();
            f.styled_text(
                "switch_detail_action",
                titles.join(" / "),
                [374., 401., 212., 20.],
                13.5,
                [255, 183, 213, 255],
                TextStyle {
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            let notes: Vec<_> = selected_owners.iter().map(|a| description(*a)).collect();
            f.text(
                "switch_detail_description",
                notes.join(""),
                [374., 422., 212., 34.],
                11.5,
                [222, 226, 238, 255],
            );
            let mut x = 374.;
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
            (132., "当前按键", color(PINK, 1.)),
            (224., "已绑定", color(BLACK, 0.92)),
            (316., "未绑定", color(BLACK, 0.38)),
        ]
        .into_iter()
        .enumerate()
        {
            let swatch = [x, 583., 10., 10.];
            rounded_all_corners(f, swatch, fill, 2., 0.);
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

        // Live binding list on the right; the selected key's owner rows
        // highlight, and every row is clickable (action rows select the
        // bound key on the diagram, or open the overlay when unbound).
        let rows = if self.switch_bindings.is_empty() {
            vec![("按键设置".to_owned(), "长按 − 打开".to_owned(), false)]
        } else {
            self.switch_bindings.clone()
        };
        let owner_rows: Vec<usize> = selected_owners.iter().map(|a| 2 + *a as usize).collect();
        for (index, (name, value, _)) in rows.iter().enumerate() {
            let y = 292. + index as f32 * 16.5;
            let rect = [846., y - 2., 304., 16.];
            let is_owner = owner_rows.contains(&index);
            if is_owner {
                rounded_all_corners(f, rect, color(PINK, 0.16), 6., 0.);
            } else if index % 2 == 0 {
                rounded_all_corners(f, rect, color([255, 255, 255], 0.5), 6., 0.);
            }
            f.rect(
                [846., y - 2., if is_owner { 4. } else { 3. }, 16.],
                if is_owner {
                    color(PINK, 1.)
                } else {
                    color(BLUE, 0.65)
                },
            );
            label(
                f,
                &format!("switch_binding_{index}"),
                name,
                [858., y, 172., 16.],
                13.,
                is_owner,
            );
            label(
                f,
                &format!("switch_binding_value_{index}"),
                value,
                [1036., y, 114., 16.],
                13.,
                true,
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
        let rect = [x, 456., width, 24.];
        rounded_all_corners(f, rect, color(BLUE, 0.95), 12., 0.);
        f.styled_text(
            format!("switch_chip_{text}"),
            text,
            [x, 459., width, 18.],
            12.,
            [248, 249, 255, 255],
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
            "A按键 · 确认"
        );
        assert_eq!(
            label_text(LabelKind::Key(PadButton::SL), &cfg.bindings, PadButton::A),
            "SL按键 · 未绑定"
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
