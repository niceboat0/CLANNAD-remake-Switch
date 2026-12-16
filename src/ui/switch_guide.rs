//! Interactive Switch controller guide for the settings page.
//!
//! Vector-drawn (rounded rects, circles, lines) in the same visual
//! language as the upstream keyboard page — selected key filled with
//! INPUT_SELECTED and white text, bound keys white at 0.65, unbound at
//! 0.2, [56, 123, 91] outlines — with the PC gamepad page's model:
//! diagram and binding list stay in sync, and the console screen is the
//! detail area (key, action, description, remap chip). Every key, chip
//! and list row pushes a hit rectangle, so the settings focus system
//! gives d-pad / confirm / touch for free.
//!
//! Nothing here is cfg-gated: the table and owner logic are unit-tested
//! on the desktop, and only the call site is horizon-only.
use super::settings_design::{ACCENT, INK, INPUT_SELECTED, MUTED, color, rounded_all_corners};
use super::{Action, Button, Frame, Rect, Ui};
use crate::render::TextStyle;
use clannad_remake::gamepad::switch::{Action as PadAction, Button as PadButton};
use glyphon::Weight;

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
    /// Hit rectangle (focus, touch, hover).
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

/// The 18 physical keys, laid out as a Switch with both Joy-Con attached:
/// card [114, 276, 1052, 330], Joy-Con [142/566, 322, 104, 202], console
/// [246, 322, 320, 202] with the screen (detail area) [260, 336, 292, 150],
/// face cluster centred (618, 398) r13 spacing 26, d-pad centred
/// (194, 462), sticks (194, 398) / (618, 468), shoulder capsules at
/// y288 (ZL/ZR) and y305 (L/R), SL/SR capsules under each Joy-Con.
pub(super) const KEYS: [GuideKey; 18] = [
    key(
        PadButton::ZL,
        [154., 288., 80., 14.],
        [154., 288., 80., 14.],
        Shape::Capsule,
        "ZL",
    ),
    key(
        PadButton::L,
        [146., 305., 96., 14.],
        [146., 305., 96., 14.],
        Shape::Capsule,
        "L",
    ),
    key(
        PadButton::ZR,
        [578., 288., 80., 14.],
        [578., 288., 80., 14.],
        Shape::Capsule,
        "ZR",
    ),
    key(
        PadButton::R,
        [570., 305., 96., 14.],
        [570., 305., 96., 14.],
        Shape::Capsule,
        "R",
    ),
    key(
        PadButton::Minus,
        [216., 330., 24., 24.],
        [219., 333., 18., 18.],
        Shape::Round,
        "−",
    ),
    key(
        PadButton::Plus,
        [572., 330., 24., 24.],
        [575., 333., 18., 18.],
        Shape::Round,
        "+",
    ),
    key(
        PadButton::LStick,
        [173., 377., 42., 42.],
        [173., 377., 42., 42.],
        Shape::Stick,
        "L",
    ),
    key(
        PadButton::DUp,
        [182., 424., 24., 24.],
        [182., 424., 24., 24.],
        Shape::DPad,
        "↑",
    ),
    key(
        PadButton::DDown,
        [182., 476., 24., 24.],
        [182., 476., 24., 24.],
        Shape::DPad,
        "↓",
    ),
    key(
        PadButton::DLeft,
        [156., 450., 24., 24.],
        [156., 450., 24., 24.],
        Shape::DPad,
        "←",
    ),
    key(
        PadButton::DRight,
        [208., 450., 24., 24.],
        [208., 450., 24., 24.],
        Shape::DPad,
        "→",
    ),
    key(
        PadButton::X,
        [605., 359., 26., 26.],
        [605., 359., 26., 26.],
        Shape::Round,
        "X",
    ),
    key(
        PadButton::A,
        [631., 385., 26., 26.],
        [631., 385., 26., 26.],
        Shape::Round,
        "A",
    ),
    key(
        PadButton::B,
        [605., 411., 26., 26.],
        [605., 411., 26., 26.],
        Shape::Round,
        "B",
    ),
    key(
        PadButton::Y,
        [579., 385., 26., 26.],
        [579., 385., 26., 26.],
        Shape::Round,
        "Y",
    ),
    key(
        PadButton::RStick,
        [597., 447., 42., 42.],
        [597., 447., 42., 42.],
        Shape::Stick,
        "R",
    ),
    key(
        PadButton::SL,
        [162., 532., 64., 18.],
        [162., 532., 64., 18.],
        Shape::Capsule,
        "SL",
    ),
    key(
        PadButton::SR,
        [586., 532., 64., 18.],
        [586., 532., 64., 18.],
        Shape::Capsule,
        "SR",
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

#[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
impl Ui {
    pub(super) fn draw_switch_guide(&mut self, f: &mut Frame) {
        // Same card as the read-only guide this replaces.
        rounded_all_corners(
            f,
            [114., 276., 1052., 330.],
            color([247, 255, 243], 0.55),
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

        // Console body: Joy-Con, middle, screen.
        for rect in [[142., 322., 104., 202.], [566., 322., 104., 202.]] {
            rounded_all_corners(f, rect, color([247, 255, 243], 0.35), 26., 0.);
            rounded_all_corners(f, rect, color([56, 123, 91], 0.45), 26., 1.2);
        }
        rounded_all_corners(
            f,
            [246., 322., 320., 202.],
            color([247, 255, 243], 0.18),
            8.,
            0.,
        );
        rounded_all_corners(
            f,
            [246., 322., 320., 202.],
            color([56, 123, 91], 0.35),
            8.,
            1.,
        );
        rounded_all_corners(
            f,
            [260., 336., 292., 150.],
            color([247, 255, 243], 0.65),
            10.,
            0.,
        );
        rounded_all_corners(
            f,
            [260., 336., 292., 150.],
            color([56, 123, 91], 0.5),
            10.,
            1.,
        );
        // D-pad cross behind its four arms.
        rounded_all_corners(
            f,
            [182., 424., 24., 76.],
            color([247, 255, 243], 0.25),
            6.,
            0.,
        );
        rounded_all_corners(
            f,
            [156., 450., 76., 24.],
            color([247, 255, 243], 0.25),
            6.,
            0.,
        );

        for key in &KEYS {
            let is_selected = key.button == selected;
            let is_bound = bound(&self.switch_masks, key.button);
            let fill = if is_selected {
                color(INPUT_SELECTED, 1.)
            } else {
                color([247, 255, 243], if is_bound { 0.65 } else { 0.2 })
            };
            let outline = color([56, 123, 91], if is_bound { 0.6 } else { 0.2 });
            match key.shape {
                Shape::Round => {
                    circle(f, key.draw, fill, 0.);
                    circle(f, key.draw, outline, 0.8);
                }
                Shape::Capsule => {
                    rounded_all_corners(f, key.draw, fill, key.draw[3] * 0.5, 0.);
                    rounded_all_corners(f, key.draw, outline, key.draw[3] * 0.5, 0.8);
                }
                Shape::DPad => {
                    rounded_all_corners(f, key.draw, fill, 5., 0.);
                    rounded_all_corners(f, key.draw, outline, 5., 0.8);
                }
                Shape::Stick => {
                    circle(f, key.draw, fill, 0.);
                    circle(f, key.draw, outline, 1.);
                    let inner = [
                        key.draw[0] + 8.,
                        key.draw[1] + 8.,
                        key.draw[2] - 16.,
                        key.draw[3] - 16.,
                    ];
                    circle(
                        f,
                        inner,
                        color(
                            if is_selected {
                                [247, 255, 243]
                            } else {
                                [56, 123, 91]
                            },
                            if is_selected { 0.35 } else { 0.18 },
                        ),
                        0.,
                    );
                }
            }
            let size = match key.shape {
                Shape::Capsule => 10.,
                Shape::Stick => 11.,
                _ => 12.,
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
                if is_selected {
                    [248, 255, 237, 255]
                } else if is_bound {
                    INK
                } else {
                    [70, 105, 85, 135]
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

        // Detail area inside the screen.
        f.styled_text(
            "switch_detail_mark",
            "✦",
            [272., 350., 18., 24.],
            16.,
            ACCENT,
            TextStyle::default(),
        );
        label(
            f,
            "switch_detail_key",
            &key_name(selected),
            [292., 348., 244., 26.],
            19.,
            true,
        );
        if selected_owners.is_empty() {
            label(
                f,
                "switch_detail_action",
                "未绑定",
                [276., 378., 260., 24.],
                16.,
                true,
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
                [276., 404., 260., 40.],
                13.,
                INK,
            );
            self.switch_chip(f, "打开按键设置", 276., Action::SwitchRemap(None));
        } else {
            let titles: Vec<_> = selected_owners.iter().map(|a| a.title()).collect();
            f.styled_text(
                "switch_detail_action",
                titles.join(" / "),
                [276., 378., 260., 24.],
                16.,
                ACCENT,
                TextStyle {
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            let notes: Vec<_> = selected_owners.iter().map(|a| description(*a)).collect();
            f.text(
                "switch_detail_description",
                notes.join("\n"),
                [276., 404., 260., 40.],
                13.,
                INK,
            );
            let mut x = 276.;
            for action in &selected_owners {
                x += self.switch_chip(
                    f,
                    &format!("改绑·{}", short_name(*action)),
                    x,
                    Action::SwitchRemap(Some(*action)),
                ) + 8.;
            }
        }

        // Legend and hint under the console, like the keyboard page.
        for (i, (x, caption, fill)) in [
            (300., "当前按键", color(INPUT_SELECTED, 1.)),
            (392., "已绑定", color([247, 255, 243], 0.65)),
            (484., "未绑定", color([247, 255, 243], 0.2)),
        ]
        .into_iter()
        .enumerate()
        {
            let swatch = [x, 536., 10., 10.];
            rounded_all_corners(f, swatch, fill, 2., 0.);
            rounded_all_corners(f, swatch, color([56, 123, 91], 0.45), 2., 1.);
            f.text(
                format!("switch_legend{i}"),
                caption,
                [x + 15., 530., 68., 23.],
                12.,
                MUTED,
            );
        }
        f.styled_text(
            "switch_guide_hint",
            "十字键移动焦点，确认键选择；长按 − 打开按键设置",
            [246., 562., 320., 20.],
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
            let rect = [700., y - 2., 448., 16.];
            let is_owner = owner_rows.contains(&index);
            if is_owner {
                rounded_all_corners(f, rect, color(INPUT_SELECTED, 0.18), 6., 0.);
            } else if index % 2 == 0 {
                rounded_all_corners(f, rect, color([247, 255, 243], 0.45), 6., 0.);
            }
            f.rect(
                [700., y - 2., if is_owner { 4. } else { 3. }, 16.],
                color(INPUT_SELECTED, if is_owner { 1. } else { 0.8 }),
            );
            label(
                f,
                &format!("switch_binding_{index}"),
                name,
                [712., y, 210., 16.],
                13.,
                is_owner,
            );
            label(
                f,
                &format!("switch_binding_value_{index}"),
                value,
                [930., y, 218., 16.],
                13.,
                true,
            );
            self.buttons.push(Button {
                rect,
                action: Action::SwitchRow(index),
            });
        }
    }

    /// A remap chip in the detail area; returns its width.
    fn switch_chip(&mut self, f: &mut Frame, text: &str, x: f32, action: Action) -> f32 {
        let width = text.chars().count() as f32 * 13. + 24.;
        let rect = [x, 448., width, 28.];
        rounded_all_corners(f, rect, color(INPUT_SELECTED, 0.92), 14., 0.);
        f.styled_text(
            format!("switch_chip_{text}"),
            text,
            [x, 452., width, 21.],
            13.,
            [248, 255, 237, 255],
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
