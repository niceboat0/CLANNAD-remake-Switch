//! Dialogue backlog. Lay out the visited lines once per language change.
pub(in crate::ui) mod gesture;
mod rewind;
use super::*;
use gesture::Touch;
use rewind::Rewind;
use crate::render::Quad;
use winit::keyboard::{Key, NamedKey};

/// On the Switch the backlog fills the whole canvas (no floating sheet) and every control is a
/// touch target of at least 48 px; the desktop keeps its paper sheet over the game.
const FULL: bool = cfg!(target_os = "horizon");
const SHEET: Rect = if FULL { [0., 0., 1280., 720.] } else { [56., 43., 1168., 634.] };
const COVER: Rect = if FULL { [0., 0., 384., 720.] } else { [56., 43., 350., 634.] };
const LIST: Rect = if FULL { [470., 124., 762., 520.] } else { [440., 140., 748., 478.] };
const HEADING_Y: f32 = if FULL { 38. } else { 62. };
const LANGUAGE_ITEM: f32 = if FULL { 48. } else { 39. };
const LANGUAGE_MENU: Rect = if FULL {
    [997., 106., 183., 10. + 4. * LANGUAGE_ITEM]
} else {
    [953., 115., 183., 166.]
};
const CLOSE: Rect = if FULL { [1188., 44., 56., 56.] } else { [1148., 69., 40., 42.] };
const NAV: [Rect; 2] = if FULL {
    [[1032., 656., 98., 52.], [1134., 656., 98., 52.]]
} else {
    [[1006., 626., 85., 40.], [1096., 626., 85., 40.]]
};
/// The rule above the footer and the "第 n 条" caption.
const FOOTER_Y: f32 = LIST[1] + LIST[3] + 1.;
const RANGE_Y: f32 = if FULL { 664. } else { 633. };
const LIST_RIGHT: f32 = LIST[0] + LIST[2];
const BODY_X: f32 = LIST[0] + 98.;
const BODY_WIDTH: f32 = LIST[2] - 152.;
const RULE: [f32; 4] = [0.25, 0.37, 0.31, 0.16];
const PAPER_INK: [u8; 4] = [37, 63, 56, 255];
const QUIET: [u8; 4] = [79, 102, 90, 255];
const PAPER: [f32; 4] = [0.95, 0.965, 0.925, 1.];
const WHITE: [u8; 4] = [255, 255, 245, 255];

struct Row {
    id: String,
    size: f32,
    names: [String; 2],
    lines: [String; 2],
    voice: Option<String>,
    start: f32,
    height: f32,
}

#[derive(Default)]
pub(super) struct History {
    rows: Vec<Row>,
    current: Option<PlaybackSnapshot>,
    rewind: Option<Rewind>,
    focus: Option<usize>,
    cover: Vec<Quad>,
    date: String,
    mode: TextMode,
    fonts: FontPreferences,
    languages_open: bool,
    nav_hover: [f32; 2],
    scroll_y: f32,
    height: f32,
    touch: Touch,
    follow: Option<gesture::Follow>,
}

fn date_caption(label: &str) -> String {
    use chrono::{Datelike, NaiveDate};
    let after = label.strip_prefix("After Story · ");
    let day = after.unwrap_or_else(|| label.split('·').next().unwrap_or("")).trim();
    let parsed = day
        .strip_suffix('日')
        .and_then(|s| s.split_once('月'))
        .and_then(|(month, date)| {
            // School uses 2003; After Story begins with April 5, Monday, in 2004.
            NaiveDate::from_ymd_opt(if after.is_some() {2004} else {2003}, month.parse().ok()?, date.parse().ok()?)
        });
    if let Some(parsed) = parsed {
        let weekday = ["一", "二", "三", "四", "五", "六", "日"]
            [parsed.weekday().num_days_from_monday() as usize];
        if after.is_some() {format!("After Story · {day}　·　星期{weekday}")} else {format!("{day}　·　星期{weekday}")}
    } else {
        day.to_owned()
    }
}

fn node_is_hillside(scene: Scene) -> bool {
    matches!(
        scene,
        Scene::NagisaA
            | Scene::NagisaB
            | Scene::NagisaC
            | Scene::NagisaD
            | Scene::NagisaE
            | Scene::Uphill
    )
}

fn primary_index(mode: TextMode) -> usize {
    usize::from(mode.primary() == FontTarget::Japanese)
}

fn line_height(text: &str, width: f32, size: f32) -> f32 {
    text::lines(text, width, size) as f32 * size * 1.5
}

impl History {
    fn layout(&mut self) {
        let primary = primary_index(self.mode);
        let mut y = 0.;
        for row in &mut self.rows {
            let mut height = line_height(&row.lines[primary], BODY_WIDTH, 21. * self.fonts.size_scale(self.mode.primary()));
            if self.mode.bilingual() {
                let secondary = if primary == 0 { FontTarget::Japanese } else { FontTarget::Game };
                height += 4. + line_height(&row.lines[1 - primary], BODY_WIDTH, 16. * self.fonts.size_scale(secondary));
            }
            row.start = y;
            row.height = height.max(line_height(&row.names[primary], 64., 15. * self.fonts.size_scale(self.mode.primary()))) + 32.;
            y += row.height;
        }
        self.height = y;
    }
    fn max_scroll(&self) -> f32 {
        (self.height - LIST[3]).max(0.)
    }
    fn navigation_enabled(&self) -> [bool; 2] {
        [self.scroll_y > 0., self.scroll_y < self.max_scroll()]
    }
    pub(super) fn tick_navigation(
        &mut self,
        delta: u64,
        pointer: (f32, f32),
        ready: bool,
        animated: bool,
    ) {
        self.tick_glide(delta);
        let blend = if animated {
            1. - (-(delta as f32) / 45.).exp()
        } else {
            1.
        };
        for (i, enabled) in self.navigation_enabled().into_iter().enumerate() {
            let hovered = ready && !self.languages_open && enabled && contains(NAV[i], pointer);
            let target = if hovered { 1. } else { 0. };
            self.nav_hover[i] += (target - self.nav_hover[i]) * blend;
        }
    }
    pub(super) fn scroll(&mut self, delta: i32) {
        if !self.languages_open {
            self.scroll_y = (self.scroll_y + delta as f32).clamp(0., self.max_scroll());
        }
    }
    pub(super) fn select_language(&mut self, mode: TextMode) {
        let at_bottom = self.scroll_y >= self.max_scroll();
        let first = self.first_visible();
        self.mode = mode;
        self.languages_open = false;
        self.layout();
        self.scroll_y = if at_bottom {
            self.max_scroll()
        } else {
            self.rows
                .get(first)
                .map_or(0., |r| r.start)
                .min(self.max_scroll())
        };
    }
    fn first_visible(&self) -> usize {
        self.rows
            .partition_point(|r| r.start + r.height <= self.scroll_y)
    }
    pub(super) fn close_languages(&mut self) -> bool {
        std::mem::take(&mut self.languages_open)
    }
    pub(super) fn toggle_languages(&mut self) {
        self.languages_open = !self.languages_open;
    }
}

fn return_arrow(f: &mut Frame, x: f32, y: f32, color: [f32; 4]) {
    for (a, b) in [
        ([1., 1.], [5., -3.]), ([1., 1.], [5., 5.]),
        ([1., 1.], [10., 1.]), ([10., 1.], [13., -1.]), ([13., -1.], [13., -5.]),
    ] {
        settings_design::line(f, [x + a[0], y + a[1]], [x + b[0], y + b[1]], color);
    }
}

fn control(f: &mut Frame, id: &str, label: &str, rect: Rect, color: [u8; 4]) {
    f.styled_text(
        id,
        label,
        rect,
        16.,
        color,
        TextStyle {
            centered: true,
            ..Default::default()
        },
    );
}

impl Ui {
    pub(super) fn controller_history_move(&mut self, delta: i32) {
        let h = &mut self.history;
        if h.rows.is_empty() || h.rewinding() { return; }
        let index = h.focus.map_or_else(|| h.first_visible(), |i| (i as i32 + delta).clamp(0, h.rows.len() as i32 - 1) as usize);
        if h.focus != Some(index) { self.audio.play_menu_hover(); }
        h.focus = Some(index);
        let row = &h.rows[index];
        if row.start < h.scroll_y || row.start + row.height > h.scroll_y + LIST[3] {
            h.scroll_y = row.start.min(h.max_scroll());
        }
    }
    pub(super) fn controller_history_replay(&mut self) -> Signal {
        let voice = self.history.focus.and_then(|i| self.history.rows.get(i)).and_then(|row| row.voice.clone());
        voice.map_or(Signal::None, |clip| self.perform(Action::HistoryVoice(clip)))
    }
    pub(super) fn open_history(&mut self) {
        let node = self.engine.node();
        let focus = if self.director.state.resource.starts_with("FGNG01") {
            0.65
        } else {
            0.5
        };
        let cover = archive::scene_picture(
            node,
            &self.director.state,
            self.director.now_ms,
            COVER,
            focus,
        );
        let current = if self.director.state.message.as_deref() != Some(&node.id) {
            None
        } else if self.director.is_message() {
            Some(self.director.snapshot())
        } else {
            self.departure.clone()
        };
        let rows = self
            .engine
            .history_nodes()
            .zip(self.direction_history.iter())
            .chain(current.as_ref().map(|snap| (node, snap)))
            .map(|(n, snapshot)| {
                let flags = &snapshot.state.flags;
                Row {
                    id: n.id.clone(),
                    size: n.text_size,
                    names: [
                        text::resolve_names(&n.speaker, false, flags),
                        text::resolve_names(n.speaker_japanese(), true, flags),
                    ],
                    lines: [
                        text::resolve_names(&n.text, false, flags),
                        text::resolve_names(n.japanese(), true, flags),
                    ],
                    voice: if snapshot.state.effects.message_voice_bound {
                        snapshot.state.effects.message_voice.clone()
                    } else {
                        n.voice.clone()
                    },
                    start: 0.,
                    height: 0.,
                }
            })
            .collect();
        self.history = History {
            rows,
            current,
            date: date_caption(&self.director.state.date),
            cover,
            mode: self.settings.text_mode,
            fonts: self.font_preferences.clone(),
            touch: self.history.touch.fresh(),
            ..Default::default()
        };
        self.history.layout();
        self.history.scroll_y = self.history.max_scroll();
    }

    pub(super) fn history_key(&mut self, key: &Key) -> Option<Signal> {
        if self.history.rewinding() {
            return match key {
                Key::Named(NamedKey::Escape | NamedKey::Enter | NamedKey::Space) =>
                    Some(self.perform(Action::FinishHistoryJump)),
                _ => None,
            };
        }
        if !self.history.languages_open && !self.history.rows.is_empty() {
            match key {
                Key::Named(NamedKey::Tab) => {
                    let h = &mut self.history;
                    let index = h.focus.map_or_else(|| h.first_visible(), |i| (i + 1) % h.rows.len());
                    h.focus = Some(index);
                    let row = &h.rows[index];
                    if row.start < h.scroll_y || row.start + row.height > h.scroll_y + LIST[3] {
                        h.scroll_y = row.start.min(h.max_scroll());
                    }
                    return Some(Signal::None);
                }
                Key::Named(NamedKey::Enter) if self.history.focus.is_some() =>
                    return Some(self.perform(Action::HistoryJump(self.history.focus.unwrap()))),
                _ => {}
            }
        }
        let delta = match key {
            Key::Named(NamedKey::PageUp) => -430,
            Key::Named(NamedKey::PageDown) => 430,
            Key::Named(NamedKey::ArrowUp) => -52,
            Key::Named(NamedKey::ArrowDown) => 52,
            Key::Named(NamedKey::Home) => i32::MIN,
            Key::Named(NamedKey::End) => i32::MAX,
            _ => return None,
        };
        Some(self.perform(Action::Scroll(delta)))
    }

    pub(super) fn draw_history(&mut self, f: &mut Frame) {
        if self.history.fonts != self.font_preferences {
            let at_bottom = self.history.scroll_y >= self.history.max_scroll();
            self.history.fonts = self.font_preferences.clone();
            self.history.layout();
            self.history.scroll_y = if at_bottom { self.history.max_scroll() } else { self.history.scroll_y.min(self.history.max_scroll()) };
        }
        let h = &self.history;
        let pointer = self.menu.local_point(false, self.cursor);
        let hover = [0.83, 0.90, 0.84, 1.];
        let [x, y, w, t] = SHEET;
        if !FULL {
            f.rect([x + 2., y + 7., w, t], [0.09, 0.15, 0.12, 0.24]);
            f.quads.last_mut().unwrap().rounding = [30., 0.];
        }
        f.horizontal_gradient(SHEET, PAPER, [0.975, 0.98, 0.95, 1.]);
        f.quads.last_mut().unwrap().rounding = [if FULL { 0. } else { 30. }, 0.];
        f.quads.extend_from_slice(&h.cover);
        f.vertical_gradient(
            [x, t + y - 230., COVER[2], 230.],
            [0.05, 0.18, 0.13, 0.],
            [0.04, 0.16, 0.12, 0.92],
        );
        let state = &self.director.state;
        f.text(
            "history_date",
            &h.date,
            [x + 28., y + t - 110., 290., 32.],
            16.,
            WHITE,
        );
        let title = if node_is_hillside(self.engine.node().scene) {
            "校门前的坡道"
        } else {
            self.archive
                .scene_title(self.engine.node())
                .unwrap_or_else(|| state.date.split('·').nth(1).unwrap_or("").trim())
        };
        f.text(
            "history_section",
            title,
            [x + 28., y + t - 76., 300., 70.],
            25.,
            WHITE,
        );
        f.text(
            "panel_heading",
            "沿途的话语",
            [LIST[0], HEADING_Y, 480., 61.],
            36.,
            PAPER_INK,
        );
        let selector_width = if h.mode.bilingual() {
            LANGUAGE_MENU[2]
        } else {
            100.
        };
        let selector = [
            LANGUAGE_MENU[0] + LANGUAGE_MENU[2] - selector_width,
            CLOSE[1],
            selector_width,
            CLOSE[3],
        ];
        if contains(selector, pointer) || h.languages_open {
            settings_design::rounded_all_corners(f, selector, hover, 19., 0.);
        }
        control(
            f,
            "history_language",
            &format!(
                "{}  {}",
                h.mode.label(),
                if cfg!(target_os = "horizon") { "▼" } else { "⌄" }
            ),
            [selector[0], selector[1] + (selector[3] - 26.) * 0.5, selector[2], 26.],
            QUIET,
        );
        self.buttons.push(Button {
            rect: selector,
            action: Action::HistoryLanguages,
        });

        // Switch closes the backlog with an upward swipe from the bottom, so the
        // desktop cross is not drawn there.
        if !FULL {
            let [cx, cy, cw, ch] = CLOSE;
            let (cx, cy) = (cx + cw * 0.5, cy + ch * 0.5);
            let ink = if contains(CLOSE, pointer) {
                [0.10, 0.37, 0.28, 1.]
            } else {
                [0.31, 0.40, 0.36, 1.]
            };
            for sign in [-1., 1.] {
                settings_design::line(f, [cx - 7., cy - sign * 7.], [cx + 7., cy + sign * 7.], ink);
            }
        }

        f.rect([LIST[0], LIST[1] - 1., LIST[2], 1.], RULE);
        let primary = primary_index(h.mode);
        let start = h.first_visible();
        let mut end = start;
        for (index, row) in h.rows.iter().enumerate().skip(start) {
            let top = LIST[1] + row.start - h.scroll_y;
            if top >= LIST[1] + LIST[3] {
                break;
            }
            end = index + 1;
            let text_start = f.text.len();
            let name = &row.names[primary];
            let narration = name.is_empty();
            let who = if narration {
                if primary == 1 { "地の文" } else { "旁白" }
            } else {
                name
            };
            let name_color = if narration {
                QUIET
            } else if row.names[0] == "朋也" {
                [52, 113, 92, 255]
            } else {
                ROSE
            };
            let line_y = top + 16.;
            let arrow = [LIST[0], line_y, 29., 30.];
            if arrow[1] >= LIST[1] && arrow[1] + arrow[3] <= LIST[1] + LIST[3] {
                let hovered = !h.languages_open && contains([LIST[0], top, LIST[2], row.height], pointer);
                let focused = h.focus == Some(index);
                let color = if hovered || focused { [0.10, 0.37, 0.27, 1.] } else { [0.35, 0.48, 0.40, 0.67] };
                return_arrow(f, arrow[0] + 6., line_y + 15., color);
                if focused {
                    f.rect([arrow[0] + 5., line_y + 26., 17., 1.], color);
                }
                let rect = if FULL {
                    [arrow[0] - 8., line_y - 9., 48., 48.]
                } else {
                    arrow
                };
                self.buttons.push(Button { rect, action: Action::HistoryJump(index) });
            }
            f.text(
                format!("history_name{index}"),
                who,
                [LIST[0] + 31., line_y + 3., 64., row.height - 16.],
                15.,
                name_color,
            );
            f.text.last_mut().unwrap().font = h.mode.primary();
            let main_height = line_height(&row.lines[primary], BODY_WIDTH, 21. * h.fonts.size_scale(h.mode.primary()));
            f.text(
                format!("history_text{index}"),
                &row.lines[primary],
                [BODY_X, line_y, BODY_WIDTH, main_height],
                21.,
                if narration { QUIET } else { PAPER_INK },
            );
            f.text.last_mut().unwrap().font = h.mode.primary();
            if h.mode.bilingual() {
                let secondary = &row.lines[1 - primary];
                f.text(
                    format!("history_text{index}.secondary"),
                    secondary,
                    [
                        BODY_X,
                        line_y + main_height + 4.,
                        BODY_WIDTH,
                        line_height(secondary, BODY_WIDTH, 16. * h.fonts.size_scale(if primary == 0 { FontTarget::Japanese } else { FontTarget::Game })),
                    ],
                    16.,
                    QUIET,
                );
                f.text.last_mut().unwrap().font = if primary == 0 {
                    FontTarget::Japanese
                } else {
                    FontTarget::Game
                };
            }
            for t in &mut f.text[text_start..] {
                t.clip = Some(LIST);
            }
            let button = [LIST_RIGHT - 41., line_y - 2., 34., 34.];
            if let Some(id) = &row.voice
                && button[1] >= LIST[1]
                && button[1] + button[3] <= LIST[1] + LIST[3]
            {
                let playing = self.audio.previewing_clip(id);
                if playing || contains(button, pointer) {
                    settings_design::rounded_all_corners(f, button, hover, 17., 0.);
                }
                if playing {
                    f.rect(
                        [button[0] + 12., button[1] + 12., 10., 10.],
                        [0.2, 0.4, 0.32, 1.],
                    );
                } else {
                    settings_design::tab_icon(
                        f,
                        2,
                        button[0] + 9.,
                        button[1] + 9.,
                        [0.27, 0.43, 0.35, 1.],
                    );
                }
                let rect = if FULL {
                    [button[0] - 7., button[1] - 7., 48., 48.]
                } else {
                    button
                };
                self.buttons.push(Button {
                    rect,
                    action: Action::HistoryVoice(id.clone()),
                });
            }
            let bottom = top + row.height;
            if bottom < LIST[1] + LIST[3] && index + 1 < h.rows.len() {
                f.rect([LIST[0], bottom - 1., LIST[2] - 9., 1.], RULE);
            }
        }
        if h.rows.is_empty() {
            f.text(
                "empty_history",
                "故事开始后，对话会留在这里。",
                [LIST[0], LIST[1] + 50., LIST[2], 55.],
                22.,
                QUIET,
            );
        } else {
            f.text(
                "history_range",
                format!(
                    "第 {}{}{} 条 / 共 {} 条",
                    start + 1,
                    if cfg!(target_os = "horizon") { "-" } else { "–" },
                    end,
                    h.rows.len()
                ),
                [LIST[0], RANGE_Y, 360., 36.],
                14.,
                QUIET,
            );
        }
        if h.max_scroll() > 0. {
            let thumb = (LIST[3] * LIST[3] / h.height).max(20.);
            let pos = h.scroll_y / h.max_scroll() * (LIST[3] - thumb);
            f.rect([LIST_RIGHT - 2., LIST[1] + pos, 3., thumb], [0.46, 0.58, 0.5, 0.65]);
        }
        f.rect([LIST[0], FOOTER_Y, LIST[2], 1.], RULE);
        for (i, enabled) in h.navigation_enabled().into_iter().enumerate() {
            let rect = NAV[i];
            let direction = if i == 0 { -1. } else { 1. };
            let amount = if enabled { h.nav_hover[i] } else { 0. };
            let color = if enabled && contains(rect, pointer) && !h.languages_open {
                [25, 105, 79, 255]
            } else if enabled {
                PAPER_INK
            } else {
                [94, 111, 101, 105]
            };
            let ink = color.map(|c| f32::from(c) / 255.);
            let center = rect[0] + rect[2] * 0.5;
            let cy = rect[1] + rect[3] * 0.5;
            let tip = center + direction * (25. + 3. * amount);
            let base = tip - direction * 4.;
            settings_design::line(f, [base, cy - 4.], [tip, cy], ink);
            settings_design::line(f, [tip, cy], [base, cy + 4.], ink);
            control(
                f,
                &format!("history_nav{i}"),
                if i == 0 { "较早" } else { "较近" },
                [rect[0] - direction * 5., cy - 12., rect[2], 24.],
                color,
            );
            if enabled {
                self.buttons.push(Button {
                    rect,
                    action: Action::Scroll(if i == 0 { -430 } else { 430 }),
                });
            }
        }
        if h.languages_open {
            f.begin_overlay();
            self.buttons.push(Button {
                rect: [0., 0., 1280., 720.],
                action: Action::HistoryLanguages,
            });
            let area = LANGUAGE_MENU;
            settings_design::rounded_all_corners(f, area, [0.98, 0.985, 0.96, 1.], 12., 0.);
            settings_design::rounded_all_corners(f, area, [0.3, 0.42, 0.35, 0.26], 12., 1.);
            for (i, mode) in TextMode::ALL.into_iter().enumerate() {
                let rect = [
                    area[0] + 5.,
                    area[1] + 5. + LANGUAGE_ITEM * i as f32,
                    area[2] - 10.,
                    LANGUAGE_ITEM,
                ];
                if mode == h.mode || contains(rect, pointer) {
                    settings_design::rounded_all_corners(f, rect, hover, 9., 0.);
                }
                control(
                    f,
                    &format!("history_mode{i}"),
                    mode.label(),
                    rect,
                    PAPER_INK,
                );
                self.buttons.push(Button {
                    rect,
                    action: Action::HistoryLanguage(mode),
                });
            }
        }
        if !FULL {
            // Keep the close control reachable above the subtitle menu's outside-click area.
            self.buttons.push(Button {
                rect: CLOSE,
                action: Action::CloseHistory,
            });
        }
    }
}
