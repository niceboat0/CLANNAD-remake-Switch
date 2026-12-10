//! The Switch settings screen, laid out like a console system page.
//!
//! A fixed header (title, autosave note), an L / R tab bar, then a scrolling list of option
//! rows (label on the left, control on the right) beside a fixed side column (preview,
//! audition, portrait), and a bottom bar with the focused option's one-line help, the page
//! reset and the return button. Only the Switch draws this; the desktop keeps its card.
//!
//! The option list scrolls by touch drag (history/gesture.rs asks [`Ui::settings_page_grab`]),
//! the right stick and Page Up / Down, and follows the controller focus. Rows scrolled under
//! the bars stay reachable by the D-pad but not by a tap: the bars cover them with inert
//! buttons.
use super::super::settings_design::{
    ACCENT, INK, MUTED, PORTRAITS, color, line, rounded_all_corners, tab_icon,
};
use super::super::settings_input::{ResetScope, SettingsRow, SliderTarget};
use super::super::{Action, Button, Frame, Rect, Ui, View, contains};
use super::{SAMPLE, SETTINGS_TABS, SettingChange, TAB_RAIL};
use crate::audio::{AudioBus, PreviewMix, VOICE_CHARACTERS};
use crate::render::TextStyle;
use glyphon::Weight;

/// Top of the scrolling page area (below the tab bar).
pub(in crate::ui) const VIEW_TOP: f32 = 164.;
/// Bottom of the scrolling page area (above the help bar).
pub(in crate::ui) const VIEW_BOTTOM: f32 = 636.;
const LIST_X: f32 = 64.;
const LIST_W: f32 = 736.;
const LABEL_X: f32 = 92.;
/// Controls end here, right-aligned in every row.
const CONTROL_RIGHT: f32 = 780.;
const ASIDE_X: f32 = 836.;
const ASIDE_W: f32 = 368.;
const ROW_H: f32 = 64.;
const SECTION_H: f32 = 46.;
/// Drawn control height inside a 64 px row (the 52 px Switch control height).
const CONTROL_H: f32 = 52.;
const PAPER: [f32; 4] = [0.90, 0.94, 0.91, 1.];
const FOOTER_Y: f32 = 644.;
const WHITE: [u8; 4] = [255, 252, 244, 255];

fn same(a: Rect, b: Rect) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}
fn middle(r: Rect) -> (f32, f32) {
    (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5)
}
fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [x, y, (right - x).max(0.), (bottom - y).max(0.)]
}
fn bold(weight: Weight) -> TextStyle {
    TextStyle {
        weight,
        ..Default::default()
    }
}

/// Layout cursor for one page: `y` is the unscrolled top of the next row.
struct Page {
    y: f32,
    scroll: f32,
}
impl Page {
    fn top(&self) -> f32 {
        self.y - self.scroll
    }
}

fn page_help(tab: usize) -> &'static str {
    match tab {
        0 => "调整场景转场、界面动画与对话框外观。",
        5 => "选择字幕语言，并为中文、日文与界面文字设置字体、效果、颜色和字号。",
        1 => "调整文字显示速度、自动阅读与快进。",
        2 => "调整各类声音的音量与开关，并可在右侧试听。",
        3 => "为每位角色单独开关配音或调整音量。",
        _ => "Switch 手柄的默认按键一览。",
    }
}

impl Ui {
    pub(in crate::ui) fn draw_switch_settings(&mut self, f: &mut Frame) {
        let tab = self.settings_tab;
        // The font page keeps its own fixed layout (dropdowns and the colour picker hit-test
        // their own coordinates), so it does not scroll.
        let scrolls = tab != 5;
        let scroll = if scrolls {
            self.settings_design.voice_scroll_value()
        } else {
            0.
        };
        // Rows moved with the page since the last frame: carry the focus along with them.
        let moved = self.settings_design.drawn_scroll - scroll;
        self.settings_design.drawn_scroll = scroll;
        if moved != 0.
            && let Some(focus) = self.panel.focus
            && self.panel.scrolled.iter().any(|r| same(*r, focus))
        {
            self.panel.focus = Some([focus[0], focus[1] + moved, focus[2], focus[3]]);
            if let Some(shown) = self.panel.focus_shown.as_mut() {
                shown[1] += moved;
            }
        }
        let focus_on_page = self
            .panel
            .focus
            .filter(|r| self.panel.content.iter().any(|c| same(*c, *r)));
        self.panel.rows.clear();
        self.panel.segments.clear();
        self.panel.scrolled.clear();

        if !scrolls {
            // Chrome first, so the colour picker's overlay stays above it.
            self.draw_switch_chrome(f, false);
        } else {
            // Quiet panels behind the list and the side column.
            let height = VIEW_BOTTOM - VIEW_TOP - 8.;
            rounded_all_corners(
                f,
                [LIST_X - 8., VIEW_TOP + 4., LIST_W + 16., height],
                color([253, 255, 248], 0.30),
                18.,
                0.,
            );
            rounded_all_corners(
                f,
                [ASIDE_X - 14., VIEW_TOP + 4., ASIDE_W + 28., height],
                color([253, 255, 248], 0.30),
                18.,
                0.,
            );
        }
        self.draw_switch_focus_band(f, focus_on_page.is_some());

        let start = self.settings_content_start(f);
        let mut page = Page {
            y: VIEW_TOP + 10.,
            scroll,
        };
        if !self.paint_settings_outgoing(f) {
            match tab {
                0 => self.switch_display_page(f, &mut page),
                1 => self.switch_reading_page(f, &mut page),
                2 => self.switch_audio_page(f, &mut page),
                3 => self.switch_voice_page(f, &mut page),
                5 => self.switch_font_page(f),
                _ => self.switch_system_page(f, &mut page),
            }
            self.finish_settings_content(f, start);
        } else {
            // While the old page leaves, the new one has no rows yet; keep the last length.
            page.y = VIEW_BOTTOM + self.settings_design.page_max - 24.;
        }
        let first = start.2.min(self.buttons.len());
        self.panel.content = self.buttons[first..].iter().map(|b| b.rect).collect();
        let content = std::mem::take(&mut self.panel.content);
        self.panel
            .scrolled
            .retain(|r| content.iter().any(|c| same(*c, *r)));
        self.panel.content = content;

        if scrolls {
            self.settings_design.page_max = (page.y + 24. - VIEW_BOTTOM).max(0.);
            self.settings_design.clamp_scroll();
            let view = [-8., VIEW_TOP, 1296., VIEW_BOTTOM - VIEW_TOP];
            for text in &mut f.text[start.1.min(f.text.len())..] {
                text.clip = Some(text.clip.map_or(view, |clip| intersect(clip, view)));
            }
            // A slider under a bar must not catch a finger meant for the bar.
            self.panel.sliders.retain(|slider| {
                let (_, y) = middle(slider.rect);
                y > VIEW_TOP && y < VIEW_BOTTOM
            });
            if std::mem::take(&mut self.panel.reveal) {
                self.reveal_switch_focus(scroll);
            }
            self.draw_switch_chrome(f, true);
        } else {
            self.settings_design.page_max = 0.;
            self.panel.reveal = false;
        }
    }

    /// Scroll so the focused row (not just its control) is fully on screen.
    fn reveal_switch_focus(&mut self, scroll: f32) {
        let Some(focus) = self.panel.focus else {
            return;
        };
        if !self.panel.scrolled.iter().any(|r| same(*r, focus)) {
            return;
        }
        let row = self
            .panel
            .rows
            .iter()
            .find(|row| contains(row.rect, middle(focus)))
            .map_or(focus, |row| row.rect);
        let top = row[1].min(focus[1]);
        let bottom = (row[1] + row[3]).max(focus[1] + focus[3]);
        let margin = 14.;
        let target = if top < VIEW_TOP + margin {
            scroll - (VIEW_TOP + margin - top)
        } else if bottom > VIEW_BOTTOM - margin {
            scroll + bottom - (VIEW_BOTTOM - margin)
        } else {
            return;
        };
        self.settings_design.scroll_to(target);
    }

    /// Touch: a drag that starts on the option list (not on a slider) scrolls the page.
    pub(in crate::ui) fn settings_page_grab(&self, local: (f32, f32)) -> bool {
        cfg!(target_os = "horizon")
            && self.view == View::Settings
            && self.settings_tab != 5
            && self.settings_design.page_max > 0.
            && local.0 >= LIST_X - 8.
            && local.0 <= LIST_X + LIST_W + 8.
            && local.1 >= VIEW_TOP
            && local.1 <= VIEW_BOTTOM
            && !self
                .panel
                .sliders
                .iter()
                .any(|slider| contains(slider.rect, self.cursor))
    }

    /// The gliding row highlight, under the rows so it never hides a control.
    fn draw_switch_focus_band(&mut self, f: &mut Frame, on_page: bool) {
        if !on_page || self.panel.reset.is_some() {
            return;
        }
        let (rect, amount) = match (self.panel.focus_shown, self.panel.focus) {
            (Some(shown), _) if self.panel.focus_amount > 0. => (shown, self.panel.focus_amount),
            (_, Some(focus)) => (focus, 1.),
            _ => return,
        };
        let (x, y) = middle(rect);
        let band = if self.settings_tab == 5 {
            [100., rect[1] - 6., 1080., rect[3] + 12.]
        } else if x < ASIDE_X - 20. {
            let height = rect[3].clamp(ROW_H - 4., ROW_H * 6.);
            [LIST_X - 2., y - height * 0.5, LIST_W + 4., height]
        } else {
            [rect[0] - 6., rect[1] - 4., rect[2] + 12., rect[3] + 8.]
        };
        rounded_all_corners(f, band, color([255, 255, 250], 0.94 * amount), 14., 0.);
        rounded_all_corners(f, band, color([16, 140, 104], 0.32 * amount), 14., 1.6);
        rounded_all_corners(
            f,
            [band[0] + 6., band[1] + 12., 5., (band[3] - 24.).max(8.)],
            color([16, 140, 104], amount),
            2.5,
            0.,
        );
    }

    /// Focus ring, drawn over everything: on a control inside a row (a segment, a slider
    /// step) and on the bars. A whole-row target has only the band under it.
    pub(in crate::ui) fn switch_focus_ring(&mut self, f: &mut Frame, rect: Rect, amount: f32) {
        let on_page = self.panel.content.iter().any(|c| same(*c, rect))
            || self
                .panel
                .focus
                .is_some_and(|focus| self.panel.content.iter().any(|c| same(*c, focus)));
        if on_page {
            let inside = rect[1] >= VIEW_TOP - 2. && rect[1] + rect[3] <= VIEW_BOTTOM + 2.;
            if !inside || rect[2] >= LIST_W - 40. {
                return;
            }
        }
        let ring = [rect[0] - 4., rect[1] - 3., rect[2] + 8., rect[3] + 6.];
        let radius = (ring[3] * 0.5).min(18.);
        rounded_all_corners(f, ring, color([255, 255, 255], 0.95 * amount), radius, 4.);
        rounded_all_corners(
            f,
            [ring[0] + 1.5, ring[1] + 1.5, ring[2] - 3., ring[3] - 3.],
            color([16, 140, 104], amount),
            radius - 1.5,
            2.4,
        );
    }

    // ----- building blocks -----

    fn switch_section(&mut self, f: &mut Frame, page: &mut Page, id: &str, title: &str) {
        let y = page.top();
        rounded_all_corners(
            f,
            [LIST_X + 10., y + 17., 4., 18.],
            color([16, 140, 104], 1.),
            2.,
            0.,
        );
        f.styled_text(
            format!("{id}_section"),
            title,
            [LIST_X + 24., y + 11., LIST_W - 40., 30.],
            19.,
            ACCENT,
            bold(Weight::BOLD),
        );
        page.y += SECTION_H;
    }

    /// One option row: label at the left, a divider under it. Returns the row rect.
    fn switch_row(
        &mut self,
        f: &mut Frame,
        page: &mut Page,
        id: &str,
        title: &str,
        help: impl Into<String>,
        enabled: bool,
    ) -> Rect {
        let y = page.top();
        let rect = [LIST_X, y, LIST_W, ROW_H];
        f.styled_text(
            format!("{id}_label"),
            title,
            [LABEL_X, y + 16., 330., 32.],
            21.,
            if enabled { INK } else { [84, 113, 102, 200] },
            bold(Weight::SEMIBOLD),
        );
        f.rect(
            [LIST_X + 18., y + ROW_H - 1., LIST_W - 36., 1.],
            color([32, 105, 81], 0.14),
        );
        self.panel.rows.push(SettingsRow {
            rect,
            title: title.to_owned(),
            help: help.into(),
        });
        page.y += ROW_H;
        rect
    }

    /// A large on/off switch at the right of `row`. `hit` is what a tap (and focus) takes.
    fn switch_toggle(
        &mut self,
        f: &mut Frame,
        id: &str,
        row: Rect,
        right: f32,
        value: bool,
        state: bool,
        hit: Rect,
        action: Action,
    ) {
        let cy = row[1] + row[3] * 0.5;
        let track = [right - 64., cy - 18., 64., 36.];
        rounded_all_corners(
            f,
            track,
            if value {
                color([12, 118, 90], 1.)
            } else {
                color([150, 176, 162], 0.6)
            },
            18.,
            0.,
        );
        let knob_x = if value { track[0] + 32. } else { track[0] + 4. };
        rounded_all_corners(
            f,
            [knob_x, cy - 14., 28., 28.],
            color([255, 252, 236], 1.),
            14.,
            0.,
        );
        if !value {
            rounded_all_corners(
                f,
                [knob_x, cy - 14., 28., 28.],
                color([72, 110, 94], 0.35),
                14.,
                1.,
            );
        }
        if state {
            f.styled_text(
                format!("{id}_state"),
                if value { "开启" } else { "关闭" },
                [track[0] - 96., cy - 14., 82., 30.],
                18.,
                if value { ACCENT } else { MUTED },
                TextStyle {
                    right_aligned: true,
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
        }
        self.buttons.push(Button { rect: hit, action });
    }

    /// A whole-row toggle: the row is the target, the switch sits at the right.
    fn switch_toggle_row(
        &mut self,
        f: &mut Frame,
        page: &mut Page,
        id: &str,
        title: &str,
        help: &str,
        value: bool,
        change: SettingChange,
    ) {
        let row = self.switch_row(f, page, id, title, help, true);
        self.switch_toggle(
            f,
            id,
            row,
            CONTROL_RIGHT,
            value,
            true,
            row,
            Action::Setting(change),
        );
    }

    /// The control rect of a row: right-aligned, `width` wide, centred vertically.
    fn control_rect(row: Rect, width: f32) -> Rect {
        [
            CONTROL_RIGHT - width,
            row[1] + (ROW_H - CONTROL_H) * 0.5,
            width,
            CONTROL_H,
        ]
    }

    /// A pill button inside the page (the voice sample and reset rows).
    fn switch_pill(&mut self, f: &mut Frame, id: &str, caption: &str, rect: Rect, action: Option<Action>) {
        let enabled = action.is_some();
        let radius = rect[3] * 0.5;
        rounded_all_corners(
            f,
            rect,
            color([253, 255, 247], if enabled { 0.82 } else { 0.35 }),
            radius,
            0.,
        );
        rounded_all_corners(
            f,
            rect,
            color([32, 105, 81], if enabled { 0.42 } else { 0.18 }),
            radius,
            1.4,
        );
        f.styled_text(
            id,
            caption,
            [rect[0] + 8., rect[1] + (rect[3] - 30.) * 0.5, rect[2] - 16., 30.],
            19.,
            if enabled { INK } else { [84, 113, 102, 170] },
            TextStyle {
                centered: true,
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        if let Some(action) = action {
            self.buttons.push(Button { rect, action });
        }
    }

    /// Mark the buttons pushed since `first` as rows that move with the scroll.
    fn mark_scrolled(&mut self, first: usize) {
        let rects: Vec<Rect> = self.buttons[first.min(self.buttons.len())..]
            .iter()
            .map(|b| b.rect)
            .collect();
        self.panel.scrolled.extend(rects);
    }

    // ----- pages -----

    fn switch_display_page(&mut self, f: &mut Frame, page: &mut Page) {
        let first = self.buttons.len();
        let animated = !self.settings.no_window_animation;
        self.switch_section(f, page, "display_motion", "画面与动画");
        let row = self.switch_row(
            f,
            page,
            "transition_speed",
            "场景转场",
            "场景切换时的过渡速度；选「无动画」会直接切换画面。",
            true,
        );
        let selected = if self.settings.no_transition_animation {
            2
        } else {
            self.settings.transition_speed
        };
        let motion = self
            .settings_design
            .transition_selection
            .selection_sample(selected, animated);
        self.draw_segmented_choices(
            f,
            "transition_speed",
            Self::control_rect(row, 360.),
            [("正常", 0), ("加快", 1), ("无动画", 2)].map(|(label, speed)| {
                (
                    label,
                    Action::Setting(SettingChange::TransitionSpeed(speed)),
                )
            }),
            selected,
            motion,
        );
        self.switch_toggle_row(
            f,
            page,
            "window_animation",
            "文本窗与菜单动画",
            "对话框、菜单与设置页的淡入和滑动动画。",
            !self.settings.no_window_animation,
            SettingChange::NoWindowAnimation,
        );
        self.switch_toggle_row(
            f,
            page,
            "click_skip",
            "单击跳过转场",
            "转场播放时轻触屏幕或按 A，可立即完成转场。",
            self.settings.click_skip_transitions,
            SettingChange::ClickSkipTransitions,
        );
        self.switch_toggle_row(
            f,
            page,
            "reduce_cpu",
            "限制帧率（30 FPS）",
            "以 30 FPS 运行以减少耗电和发热，动画会稍欠流畅。",
            self.settings.reduce_cpu,
            SettingChange::ReduceCpu,
        );
        self.switch_section(f, page, "display_window", "对话框");
        let row = self.switch_row(
            f,
            page,
            "window_opacity",
            "对话框不透明度",
            "数值越低，越能透过对话框看到背景画面。",
            true,
        );
        self.settings_slider(
            f,
            "window_opacity",
            Self::control_rect(row, 400.),
            SliderTarget::Opacity,
            true,
        );
        self.mark_scrolled(first);

        let preview = [ASIDE_X, VIEW_TOP + 18., ASIDE_W, ASIDE_W * 9. / 16.];
        self.settings_preview(f, "display", preview, false);
        f.styled_text(
            "display_preview_caption",
            "预览 · 当前场景与对话框",
            [ASIDE_X, preview[1] + preview[3] + 12., ASIDE_W, 26.],
            16.,
            MUTED,
            TextStyle {
                centered: true,
                ..Default::default()
            },
        );
    }

    fn switch_reading_page(&mut self, f: &mut Frame, page: &mut Page) {
        let first = self.buttons.len();
        self.switch_section(f, page, "reading_text", "文字显示");
        let instant = self.settings.instant_text;
        let row = self.switch_row(
            f,
            page,
            "text_speed",
            "文字速度",
            if instant {
                "已开启「立即显示整句」，文字速度暂不生效。"
            } else {
                "文字逐字出现的速度，数值越大越快。"
            },
            !instant,
        );
        self.settings_slider(
            f,
            "text_speed",
            Self::control_rect(row, 420.),
            SliderTarget::TextSpeed,
            !instant,
        );
        self.switch_toggle_row(
            f,
            page,
            "instant_text",
            "立即显示整句",
            "每句文字直接完整显示，不再逐字出现。",
            instant,
            SettingChange::InstantText,
        );
        let row = self.switch_row(
            f,
            page,
            "auto_speed",
            "自动阅读等待",
            "自动模式下，一句显示完后等待多久再进入下一句。",
            true,
        );
        // Display short first while retaining the saved timing values (0 = long, 1 = short).
        let waits = [("较短", 1), ("较长", 0), ("不等待", 2)];
        let selected = waits
            .iter()
            .position(|&(_, speed)| speed == self.settings.auto_speed)
            .unwrap_or(2);
        let motion = self
            .settings_design
            .reading_wait_selection
            .selection_sample(selected, !self.settings.no_window_animation);
        self.draw_segmented_choices(
            f,
            "auto_speed",
            Self::control_rect(row, 360.),
            waits.map(|(label, speed)| (label, Action::Setting(SettingChange::AutoSpeed(speed)))),
            selected,
            motion,
        );
        self.switch_section(f, page, "reading_assist", "快进与配音");
        self.switch_toggle_row(
            f,
            page,
            "skip_unread",
            "允许快进未读文字",
            "关闭时快进会停在没读过的文字前。按住快进键可连续快进。",
            self.settings.skip_unread,
            SettingChange::SkipUnread,
        );
        self.switch_toggle_row(
            f,
            page,
            "continue_voice",
            "换句时继续配音",
            "推进到下一句时，不打断正在播放的配音。",
            self.settings.audio.continue_voice,
            SettingChange::ContinueVoice,
        );
        self.switch_toggle_row(
            f,
            page,
            "show_date",
            "剧情日期显示",
            "在画面左下角显示当前剧情的日期。",
            self.settings.show_date,
            SettingChange::ShowDate,
        );
        self.mark_scrolled(first);

        let preview = [ASIDE_X, VIEW_TOP + 18., ASIDE_W, ASIDE_W * 9. / 16.];
        self.settings_preview(f, "reading", preview, true);
        let below = preview[1] + preview[3] + 14.;
        self.settings_button(
            f,
            "preview_replay",
            "重播文字预览",
            [ASIDE_X, below, ASIDE_W, CONTROL_H],
            Action::ReplayPreview,
            true,
            false,
        );
        f.text(
            "auto_wait_preview",
            format!(
                "此句自动等待 {:.2} 秒\n有配音时，等待配音结束",
                self.settings
                    .auto_wait_ms(SAMPLE.chars().filter(|c| *c != '\n').count())
                    as f32
                    / 1000.
            ),
            [ASIDE_X, below + CONTROL_H + 14., ASIDE_W, 60.],
            17.,
            MUTED,
        );
    }

    fn switch_audio_page(&mut self, f: &mut Frame, page: &mut Page) {
        let first = self.buttons.len();
        self.switch_section(f, page, "audio_volume", "音量");
        for (i, bus) in AudioBus::ALL.into_iter().enumerate() {
            let enabled = self.settings.audio.enabled[i];
            let row = self.switch_row(
                f,
                page,
                &format!("audio_bus{i}"),
                bus.label(),
                format!(
                    "{}的音量；右侧开关可单独静音{}。",
                    bus.label(),
                    if i == 0 { "全部声音" } else { "这一类声音" }
                ),
                true,
            );
            let toggle_hit = [CONTROL_RIGHT - 80., row[1] + 4., 96., ROW_H - 8.];
            let slider = [LABEL_X + 162., row[1] + (ROW_H - CONTROL_H) * 0.5, 410., CONTROL_H];
            self.settings_slider(
                f,
                &format!("audio_volume{i}"),
                slider,
                SliderTarget::Audio(bus),
                true,
            );
            self.switch_toggle(
                f,
                &format!("audio_enabled{i}"),
                row,
                CONTROL_RIGHT,
                enabled,
                false,
                toggle_hit,
                Action::Setting(SettingChange::AudioEnabled(bus)),
            );
        }
        self.switch_section(f, page, "audio_more", "配音与切换");
        self.switch_toggle_row(
            f,
            page,
            "bgm_ducking",
            "配音时降低音乐",
            "角色说话时自动压低背景音乐。",
            self.settings.audio.bgm_ducking,
            SettingChange::BgmDucking,
        );
        let ducking = self.settings.audio.bgm_ducking;
        let row = self.switch_row(
            f,
            page,
            "duck_volume",
            "压低后的音乐音量",
            if ducking {
                "压低时保留的音乐比例；75% 表示降低四分之一。"
            } else {
                "先开启「配音时降低音乐」，再调整压低的程度。"
            },
            ducking,
        );
        self.settings_slider(
            f,
            "duck_volume",
            Self::control_rect(row, 400.),
            SliderTarget::Duck,
            ducking,
        );
        self.switch_toggle_row(
            f,
            page,
            "mute_unfocused",
            "离开游戏时静音",
            "打开 HOME 菜单等离开游戏画面时，将声音静音。",
            self.settings.audio.mute_unfocused,
            SettingChange::MuteUnfocused,
        );
        self.mark_scrolled(first);

        // Side column: audition.
        f.styled_text(
            "audition_heading",
            "试听",
            [ASIDE_X, VIEW_TOP + 18., ASIDE_W, 32.],
            22.,
            INK,
            bold(Weight::BOLD),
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
            let rect = [ASIDE_X, VIEW_TOP + 62. + index as f32 * 64., ASIDE_W, 56.];
            let playing = current == Some(mode);
            rounded_all_corners(
                f,
                rect,
                color([253, 255, 247], if playing { 0.92 } else { 0.55 }),
                16.,
                0.,
            );
            rounded_all_corners(
                f,
                rect,
                color([32, 105, 81], if playing { 0.55 } else { 0.22 }),
                16.,
                1.3,
            );
            // The row's own target is 48 px tall inside the 56 px card.
            self.draw_audition_row(
                f,
                &format!("audio_preview{index}"),
                name,
                [rect[0] + 10., rect[1] + 4., rect[2] - 20., 48.],
                playing,
                Some(Action::AudioPreview(mode)),
            );
            if playing {
                f.styled_text(
                    "audio_preview_status",
                    "正在试听",
                    [rect[0] + rect[2] - 120., rect[1] + 15., 104., 26.],
                    16.,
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
            "最多试听 20 秒，再按一次当前项停止。"
        };
        f.text(
            "audio_help",
            note,
            [ASIDE_X, VIEW_TOP + 262., ASIDE_W, 26.],
            16.,
            MUTED,
        );
        f.text(
            "movie_audio_help",
            "影片音量为后续内容预设。",
            [ASIDE_X, VIEW_TOP + 292., ASIDE_W, 26.],
            16.,
            MUTED,
        );
    }

    fn switch_voice_page(&mut self, f: &mut Frame, page: &mut Page) {
        let first = self.buttons.len();
        let selected = self.settings_design.character;
        self.switch_section(f, page, "voice_pick", "选择角色");
        // Five rows of four names. Each name is its own 52 px target.
        let grid_top = page.top();
        let columns = 4;
        let cell_w = (LIST_W - 24.) / columns as f32;
        let pitch = 58.;
        for character in &VOICE_CHARACTERS {
            let i = usize::from(character.code);
            let x = LIST_X + 12. + (i % columns) as f32 * cell_w;
            let y = grid_top + (i / columns) as f32 * pitch;
            let rect = [x + 4., y + 2., cell_w - 8., CONTROL_H];
            let is_selected = i == selected;
            rounded_all_corners(
                f,
                rect,
                if is_selected {
                    color([12, 92, 72], 1.)
                } else {
                    color([253, 255, 247], 0.62)
                },
                rect[3] * 0.5,
                0.,
            );
            if !is_selected {
                rounded_all_corners(f, rect, color([32, 105, 81], 0.20), rect[3] * 0.5, 1.);
            }
            f.styled_text(
                format!("voice_select{i}"),
                character.name,
                [rect[0], rect[1] + 11., rect[2], 30.],
                19.,
                if is_selected { WHITE } else { INK },
                TextStyle {
                    centered: true,
                    weight: if is_selected {
                        Weight::BOLD
                    } else {
                        Weight::MEDIUM
                    },
                    ..Default::default()
                },
            );
            self.buttons.push(Button {
                rect,
                action: Action::SelectVoice(i),
            });
        }
        let rows = VOICE_CHARACTERS.len().div_ceil(columns) as f32;
        let grid_height = rows * pitch + 6.;
        self.panel.rows.push(SettingsRow {
            rect: [LIST_X, grid_top, LIST_W, grid_height],
            title: "选择角色".into(),
            help: "选择要单独调整配音的角色，共 20 位。".into(),
        });
        page.y += grid_height;

        let i = selected;
        let name = VOICE_CHARACTERS[i].name;
        let enabled = self.settings.audio.character_enabled[i];
        self.switch_section(f, page, "voice_settings", &format!("{name} · 配音设置"));
        self.switch_toggle_row(
            f,
            page,
            "character_enabled",
            "角色配音",
            "开启或关闭这位角色的全部配音。",
            enabled,
            SettingChange::CharacterEnabled(i),
        );
        let note = if !self.settings.audio.enabled[0] || self.settings.audio.volumes[0] <= 0. {
            "总音量已静音，请在「声音」页开启。"
        } else if self.settings.audio.bus_gain(AudioBus::Voice, true) <= 0. {
            "角色配音总开关已关闭，请在「声音」页开启。"
        } else {
            "100% 为原始音量，最高 200%。只影响这位角色。"
        };
        let row = self.switch_row(f, page, "voice_volume", "相对音量", note, enabled);
        self.settings_design
            .volume
            .sync(self.settings.audio.character_volumes[i]);
        if self.settings.no_window_animation {
            self.settings_design.volume.tick_duration(0, false, 240);
        }
        let displayed = self.settings_design.volume.value;
        self.settings_slider_presented(
            f,
            "character_volume",
            Self::control_rect(row, 430.),
            SliderTarget::Character(i),
            enabled,
            displayed,
        );
        let playing = self.audio.previewing_character(i);
        let available = self.voice_preview_id(i).is_some();
        let audible = self.settings.audio.voice_gain(i as u8, true) > 0.;
        let row = self.switch_row(
            f,
            page,
            "character_preview",
            "试听配音",
            "播放这位角色的一段配音，再按一次停止。",
            available && audible,
        );
        self.switch_pill(
            f,
            "character_preview_button",
            if playing {
                "停止试听"
            } else if !available {
                "暂无语音样本"
            } else if !audible {
                "已静音"
            } else {
                "播放"
            },
            Self::control_rect(row, 200.),
            (playing || available && audible).then_some(Action::VoicePreview(i)),
        );
        let row = self.switch_row(
            f,
            page,
            "voice_restore",
            "恢复该角色默认",
            "将这位角色的配音开关与音量恢复为默认值。",
            true,
        );
        self.switch_pill(
            f,
            "voice_restore_button",
            "恢复默认",
            Self::control_rect(row, 200.),
            Some(Action::RequestReset(ResetScope::Character(i))),
        );
        self.mark_scrolled(first);

        // Side column: the selected character's portrait, crossfading on a change.
        let start = (f.quads.len(), f.text.len());
        if self.settings.no_window_animation {
            self.settings_design.voice.tick(0, false);
        }
        if !self.settings_design.voice.paint_outgoing(f) {
            let size = 300.;
            let frame = [ASIDE_X + (ASIDE_W - size) * 0.5, VIEW_TOP + 22., size, size];
            rounded_all_corners(f, frame, color([245, 255, 240], 0.45), 14., 0.);
            if let Some((resource, crop)) = PORTRAITS.get(i) {
                if let Some(art) = clannad_remake::assets::art(resource) {
                    f.image(
                        [frame[0] + 6., frame[1] + 6., size - 12., size - 12.],
                        art.texture,
                        1.,
                    );
                    let quad = f.quads.last_mut().unwrap();
                    quad.uv = [
                        crop[0] / art.size[0],
                        crop[1] / art.size[1],
                        crop[2] / art.size[0],
                        crop[3] / art.size[1],
                    ];
                    quad.rounding = [10., 0.];
                }
            } else {
                f.styled_text(
                    "voice_portrait_placeholder",
                    "暂无头像",
                    [frame[0], frame[1] + size * 0.5 - 16., size, 32.],
                    21.,
                    MUTED,
                    TextStyle {
                        centered: true,
                        ..Default::default()
                    },
                );
            }
            rounded_all_corners(f, frame, color([32, 105, 81], 0.4), 14., 1.2);
            f.styled_text(
                "voice_selected_name",
                name,
                [ASIDE_X, frame[1] + size + 14., ASIDE_W, 36.],
                26.,
                INK,
                TextStyle {
                    centered: true,
                    weight: Weight::BOLD,
                    ..Default::default()
                },
            );
            f.styled_text(
                "voice_status",
                if enabled {
                    "配音已开启"
                } else {
                    "配音已关闭"
                },
                [ASIDE_X, frame[1] + size + 54., ASIDE_W, 26.],
                17.,
                if enabled { ACCENT } else { MUTED },
                TextStyle {
                    centered: true,
                    ..Default::default()
                },
            );
            self.settings_design.voice.finish(f, start);
        }
    }

    fn switch_system_page(&mut self, f: &mut Frame, page: &mut Page) {
        self.switch_section(f, page, "system_guide", "Switch 按键说明（默认布局）");
        let cfg = clannad_remake::gamepad::Config::default();
        let actions = clannad_remake::gamepad::Action::ALL;
        let rows = actions.len().div_ceil(2);
        let cell_h = 50.;
        let cell_w = (LIST_W - 24.) / 2.;
        let top = page.top();
        for (index, action) in actions.iter().enumerate() {
            let column = index / rows;
            let row = index % rows;
            let x = LIST_X + 12. + column as f32 * cell_w;
            let y = top + row as f32 * cell_h;
            f.styled_text(
                format!("sw_act{index}"),
                action.title(),
                [x + 16., y + 12., cell_w * 0.55, 28.],
                18.,
                INK,
                bold(Weight::MEDIUM),
            );
            f.styled_text(
                format!("sw_key{index}"),
                clannad_remake::gamepad::glyphs(cfg.binding(*action)),
                [x + cell_w * 0.45, y + 12., cell_w * 0.55 - 20., 28.],
                18.,
                ACCENT,
                TextStyle {
                    right_aligned: true,
                    weight: Weight::SEMIBOLD,
                    ..Default::default()
                },
            );
            f.rect(
                [x + 10., y + cell_h - 1., cell_w - 20., 1.],
                color([32, 105, 81], 0.12),
            );
        }
        let height = rows as f32 * cell_h + 8.;
        self.panel.rows.push(SettingsRow {
            rect: [LIST_X, top, LIST_W, height],
            title: "按键说明".into(),
            help: "表中为默认按键。改键请长按手柄设置键，打开按键设置。".into(),
        });
        page.y += height;

        // Side column: the controller artwork (2:1) and the remap notes.
        let art = [ASIDE_X, VIEW_TOP + 22., ASIDE_W, ASIDE_W * 0.5];
        f.image(art, crate::render::SWITCH_GUIDE_TEXTURE, 1.);
        f.quads.last_mut().unwrap().rounding = [10., 0.];
        for (index, note) in [
            "A 确认 / B 返回，L / R 切换设置分类。",
            "改键：长按手柄设置键打开按键设置。",
            "同时按住 + 与 - 3 秒，可恢复默认按键。",
        ]
        .into_iter()
        .enumerate()
        {
            f.text(
                format!("system_note{index}"),
                note,
                [ASIDE_X, art[1] + art[3] + 18. + index as f32 * 30., ASIDE_W, 26.],
                16.,
                MUTED,
            );
        }
    }

    /// The font page keeps its own rows; give it the same section heading as the others.
    fn switch_font_page(&mut self, f: &mut Frame) {
        rounded_all_corners(f, [117., 189., 4., 18.], color([16, 140, 104], 1.), 2., 0.);
        f.styled_text(
            "fonts_section",
            "字幕与字体",
            [131., 183., 600., 30.],
            19.,
            ACCENT,
            bold(Weight::BOLD),
        );
        self.draw_font_settings(f);
    }

    // ----- chrome -----

    /// Header, tab bar and help bar. With `occlude`, opaque bars first cover rows that
    /// scrolled past the page area, and inert buttons stop taps on rows hidden there.
    fn draw_switch_chrome(&mut self, f: &mut Frame, occlude: bool) {
        if occlude {
            f.rect([-8., -96., 1296., VIEW_TOP + 96.], PAPER);
            f.rect([-8., VIEW_BOTTOM, 1296., 820. - VIEW_BOTTOM], PAPER);
            if self.font_color_picker.is_none() {
                for rect in [
                    [0., 0., 1280., VIEW_TOP],
                    [0., VIEW_BOTTOM, 1280., 720. - VIEW_BOTTOM],
                ] {
                    self.buttons.push(Button {
                        rect,
                        action: Action::Ignore,
                    });
                }
            }
        }
        let picker = self.font_color_picker.is_some();
        self.draw_switch_header(f);
        self.draw_switch_tab_bar(f, !picker);
        self.draw_switch_footer(f, !picker);
    }

    fn draw_switch_header(&mut self, f: &mut Frame) {
        f.styled_text(
            "panel_heading",
            "环境设置",
            [64., 18., 220., 42.],
            30.,
            INK,
            bold(Weight::BOLD),
        );
        f.text(
            "settings_subtitle",
            "让故事，以你喜欢的方式继续。",
            [204., 31., 420., 26.],
            16.,
            MUTED,
        );
        // Autosave note with a drawn check (the Switch font has no check glyph).
        let tint = color([16, 120, 90], 0.9);
        line(f, [1060., 41.], [1065., 46.], tint);
        line(f, [1065., 46.], [1074., 35.], tint);
        f.styled_text(
            "settings_saved_note",
            "更改自动保存",
            [1080., 28., 136., 28.],
            17.,
            MUTED,
            bold(Weight::SEMIBOLD),
        );
    }

    fn draw_switch_tab_bar(&mut self, f: &mut Frame, interactive: bool) {
        let bar = [64., 84., 1152., 64.];
        rounded_all_corners(f, bar, color([20, 48, 38], 0.08), 32., 0.);
        let animated = !self.settings.no_window_animation;
        let [rail_x, _, rail_w, _] = TAB_RAIL;
        let cell = rail_w / SETTINGS_TABS.len() as f32;
        let center = self
            .settings_design
            .tab_center(animated)
            .clamp(rail_x + cell * 0.5, rail_x + rail_w - cell * 0.5);
        let pill = [center - cell * 0.5 + 3., 90., cell - 6., 52.];
        rounded_all_corners(f, pill, color([12, 92, 72], 1.), 26., 0.);
        let position = SETTINGS_TABS
            .iter()
            .position(|&(id, _)| id == self.settings_tab)
            .unwrap_or(0);
        for (index, title) in SETTINGS_TABS {
            let [x, _, width, _] = Self::settings_tab_rect(index);
            let selected = self.settings_tab == index;
            let ink = if selected { WHITE } else { [24, 52, 42, 255] };
            let size = 20.;
            let text_width = title.chars().count() as f32 * size;
            let total = 26. + text_width;
            let left = x + (width - total) * 0.5;
            let [r, g, b, _] = ink;
            tab_icon(f, index, left, 108., color([r, g, b], 1.));
            f.styled_text(
                format!("settings_tab{index}"),
                title,
                [left + 26., 101., width - (left - x) - 26., 30.],
                size,
                ink,
                bold(if selected { Weight::BOLD } else { Weight::SEMIBOLD }),
            );
            if interactive {
                self.buttons.push(Button {
                    rect: Self::settings_tab_hit_rect(index),
                    action: Action::SettingsTab(index),
                });
            }
        }
        // The shoulder keys page through the tabs (wrapping); tapping them does the same.
        let count = SETTINGS_TABS.len();
        for (id, caption, x, step) in [
            ("settings_tab_prev_key", "L", 76., count - 1),
            ("settings_tab_next_key", "R", 1164., 1),
        ] {
            let key = [x, 100., 40., 32.];
            rounded_all_corners(f, key, color([24, 52, 42], 0.86), 9., 0.);
            f.styled_text(
                id,
                caption,
                [key[0], 103., key[2], 26.],
                18.,
                WHITE,
                TextStyle {
                    centered: true,
                    weight: Weight::BOLD,
                    ..Default::default()
                },
            );
            if interactive {
                self.buttons.push(Button {
                    rect: [x - 12., 84., 64., 64.],
                    action: Action::SettingsTab(SETTINGS_TABS[(position + step) % count].0),
                });
            }
        }
        f.rect([64., 156., 1152., 1.], color([32, 105, 81], 0.16));
    }

    fn draw_switch_footer(&mut self, f: &mut Frame, interactive: bool) {
        f.rect([-8., FOOTER_Y, 1296., 820. - FOOTER_Y], color([214, 232, 221], 1.));
        f.rect([-8., FOOTER_Y, 1296., 1.], color([32, 105, 81], 0.22));
        // The focused (or last touched) option's one-line help.
        let focus = self
            .panel
            .focus
            .filter(|r| self.panel.content.iter().any(|c| same(*c, *r)));
        let pointer = self.menu.local_point(false, self.cursor);
        let row = focus
            .and_then(|r| {
                self.panel
                    .rows
                    .iter()
                    .find(|row| contains(row.rect, middle(r)))
            })
            .or_else(|| {
                (pointer.1 > VIEW_TOP && pointer.1 < VIEW_BOTTOM)
                    .then(|| self.panel.rows.iter().find(|row| contains(row.rect, pointer)))
                    .flatten()
            })
            .cloned();
        let tab_title = SETTINGS_TABS
            .iter()
            .find(|&&(id, _)| id == self.settings_tab)
            .map_or("环境设置", |&(_, title)| title);
        let (title, help) = row.map_or_else(
            || (tab_title.to_owned(), page_help(self.settings_tab).to_owned()),
            |row| (row.title, row.help),
        );
        f.styled_text(
            "settings_help_title",
            title,
            [64., FOOTER_Y + 10., 720., 28.],
            19.,
            INK,
            bold(Weight::BOLD),
        );
        f.text(
            "settings_help",
            help,
            [64., FOOTER_Y + 40., 730., 28.],
            16.,
            MUTED,
        );

        // Page reset (or, on the read-only controller page, every setting).
        let (caption, scope) = if self.settings_tab == 4 {
            ("恢复全部设置…", ResetScope::All)
        } else {
            ("恢复本页默认", ResetScope::Page(self.settings_tab))
        };
        let reset = [808., FOOTER_Y + 11., 176., 54.];
        rounded_all_corners(f, reset, color([253, 255, 247], 0.85), 27., 0.);
        rounded_all_corners(f, reset, color([32, 105, 81], 0.38), 27., 1.4);
        f.styled_text(
            "settings_page_reset",
            caption,
            [reset[0], reset[1] + 13., reset[2], 30.],
            18.,
            INK,
            TextStyle {
                centered: true,
                weight: Weight::SEMIBOLD,
                ..Default::default()
            },
        );
        // Return, with its B key.
        let back = [1000., FOOTER_Y + 11., 216., 54.];
        rounded_all_corners(f, back, color([12, 92, 72], 1.), 27., 0.);
        let key = [back[0] + 16., back[1] + 13., 30., 28.];
        rounded_all_corners(f, key, color([255, 252, 244], 0.95), 14., 0.);
        f.styled_text(
            "settings_return_key",
            "B",
            [key[0], key[1] + 2., key[2], 24.],
            16.,
            [12, 92, 72, 255],
            TextStyle {
                centered: true,
                weight: Weight::BOLD,
                ..Default::default()
            },
        );
        f.styled_text(
            "settings_return",
            if self.previous == View::Title {
                "返回标题"
            } else {
                "返回游戏"
            },
            [back[0] + 56., back[1] + 12., back[2] - 68., 30.],
            21.,
            WHITE,
            bold(Weight::BOLD),
        );
        if interactive {
            self.buttons.push(Button {
                rect: reset,
                action: Action::RequestReset(scope),
            });
            self.buttons.push(Button {
                rect: back,
                action: Action::ReturnFromSettings,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_rows_and_bars_keep_touch_sized_and_apart() {
        assert!(ROW_H >= 48. && CONTROL_H >= 48.);
        assert!(VIEW_TOP > TAB_RAIL[1] + TAB_RAIL[3] + 5.);
        assert!(VIEW_BOTTOM <= FOOTER_Y);
        assert!(CONTROL_RIGHT + 23. < ASIDE_X);
    }
}
