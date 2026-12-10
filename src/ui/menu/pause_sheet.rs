//! Switch pause page. A full-screen paper sheet that rises from the bottom and pushes
//! the game view up out of the screen (see `MenuState::game_push`). The left column is
//! the current scene with its date, chapter and the line being read; the right side is
//! the actions, grouped: one wide "continue", the save/load/backlog tiles, the quick
//! tiles with settings, and a quieter "return to title". Every target is at least 64 px.
//! Focus is a soft filled accent that eases in, never an outline box.
use super::*;
use crate::ui::settings_design::{color, rounded_all_corners};

pub(super) const COUNT: usize = 8;

/// Left scene column.
const COVER: Rect = [0., 0., 440., 720.];
const RIGHT_X: f32 = 488.;
const RIGHT_W: f32 = 744.;
const GAP: f32 = 12.;
const TILE_W: f32 = (RIGHT_W - 2. * GAP) / 3.;
const ROW1_Y: f32 = 292.;
const ROW2_Y: f32 = 432.;
const TILE_H: f32 = 124.;

/// Same paper and inks as the Switch backlog, so the two pages read as one family.
const PAPER: [f32; 4] = [0.95, 0.965, 0.925, 1.];
const INK: [u8; 4] = [37, 63, 56, 255];
const QUIET: [u8; 4] = [79, 102, 90, 255];
const WHITE: [u8; 4] = [255, 255, 245, 255];
/// Filled focus, the same green as the selected settings tab.
const ACCENT: [u8; 3] = [12, 92, 72];
const DEEP: [f32; 4] = [0.04, 0.16, 0.12, 1.];

/// (label, note, glyph) per tile. Glyphs index `icon_stroked`.
const ITEMS: [(&str, &str, usize); COUNT] = [
    ("继续阅读", "回到刚才的场景", 0),
    ("保存", "写入存档位", 1),
    ("读取", "从存档继续", 2),
    ("历史记录", "回顾说过的话", 3),
    ("快速保存", "存入快速栏位", 1),
    ("快速读取", "读取快速栏位", 2),
    ("环境设置", "文字、声音与画面", 4),
    ("返回标题", "", 5),
];
/// Rows for D-pad movement.
const ROWS: [&[usize]; 4] = [&[0], &[1, 2, 3], &[4, 5, 6], &[7]];

pub(super) fn tile(index: usize) -> Rect {
    match index {
        0 => [RIGHT_X, 168., RIGHT_W, 104.],
        1..=3 => [
            RIGHT_X + (index - 1) as f32 * (TILE_W + GAP),
            ROW1_Y,
            TILE_W,
            TILE_H,
        ],
        4..=6 => [
            RIGHT_X + (index - 4) as f32 * (TILE_W + GAP),
            ROW2_Y,
            TILE_W,
            TILE_H,
        ],
        _ => [RIGHT_X, 588., 264., 64.],
    }
}

pub(super) fn tile_at(point: (f32, f32)) -> Option<usize> {
    (0..COUNT).find(|&i| contains(tile(i), point))
}

pub(super) fn action(index: usize) -> Action {
    match index {
        0 => Action::Back,
        1 => Action::Open(View::Save),
        2 => Action::Open(View::Load),
        3 => Action::Open(View::History),
        4 => Action::Save(0),
        5 => Action::Load(0),
        6 => Action::Open(View::Settings),
        7 => Action::Open(View::TitleConfirm),
        _ => Action::Back,
    }
}

pub(super) fn step(selection: usize, dir: GridDir) -> usize {
    let selection = selection.min(COUNT - 1);
    let (row, col) = ROWS
        .iter()
        .enumerate()
        .find_map(|(r, items)| items.iter().position(|&i| i == selection).map(|c| (r, c)))
        .unwrap_or((0, 0));
    let items = ROWS[row];
    match dir {
        GridDir::Left => items[(col + items.len() - 1) % items.len()],
        GridDir::Right => items[(col + 1) % items.len()],
        GridDir::Up | GridDir::Down => {
            let next = if matches!(dir, GridDir::Up) {
                (row + ROWS.len() - 1) % ROWS.len()
            } else {
                (row + 1) % ROWS.len()
            };
            let target = ROWS[next];
            // Leaving a single wide row lands on the first tile of the next one.
            let col = if items.len() == 1 { 0 } else { col };
            target[col.min(target.len() - 1)]
        }
    }
}

fn mix(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8)
}
fn mix_tint(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn label(f: &mut Frame, id: String, value: &str, rect: Rect, size: f32, ink: [u8; 4], bold: bool) {
    f.styled_text(
        id,
        value,
        rect,
        size,
        ink,
        TextStyle {
            weight: if bold { Weight::SEMIBOLD } else { Weight::NORMAL },
            ..Default::default()
        },
    );
}

fn shorten(value: &str, limit: usize) -> String {
    let flat: String = value.chars().filter(|c| *c != '\n').collect();
    let flat = flat.trim();
    if flat.chars().count() <= limit {
        flat.to_string()
    } else {
        let mut cut: String = flat.chars().take(limit.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

impl Ui {
    /// The scene picture for the cover column, built once per node and background.
    fn pause_cover_ready(&mut self) {
        let node = self.engine.node();
        let resource = &self.director.state.resource;
        if self
            .menu
            .cover
            .as_ref()
            .is_some_and(|(id, res, _)| *id == node.id && res == resource)
        {
            return;
        }
        let focus = if resource.starts_with("FGNG01") { 0.65 } else { 0.5 };
        let quads = super::super::archive::scene_picture(
            node,
            &self.director.state,
            self.director.now_ms,
            COVER,
            focus,
        );
        self.menu.cover = Some((node.id.clone(), resource.clone(), quads));
    }

    fn pause_cover(&mut self, f: &mut Frame) {
        let [x, y, w, h] = COVER;
        f.rect(COVER, DEEP);
        self.pause_cover_ready();
        if let Some((_, _, quads)) = &self.menu.cover {
            f.quads.extend(quads.iter().cloned());
        }
        // Legible type over any scene: a soft top veil and a deep bottom one.
        f.vertical_gradient([x, y, w, 150.], [DEEP[0], DEEP[1], DEEP[2], 0.62], [DEEP[0], DEEP[1], DEEP[2], 0.]);
        f.vertical_gradient(
            [x, y + h - 380., w, 380.],
            [DEEP[0], DEEP[1], DEEP[2], 0.],
            [DEEP[0], DEEP[1], DEEP[2], 0.94],
        );
        // A soft edge where the paper begins.
        f.horizontal_gradient([x + w, y, 22., h], [0.05, 0.12, 0.09, 0.14], [0.05, 0.12, 0.09, 0.]);

        label(f, "pause_cover_state".into(), "正在阅读", [36., 36., 300., 26.], 16., [255, 255, 245, 220], true);
        let state = &self.director.state;
        let mut parts = state.date.split('·').map(str::trim).filter(|p| !p.is_empty());
        let date = parts.next().unwrap_or("").to_string();
        let chapter = parts.collect::<Vec<_>>().join(" · ");
        let node = self.engine.node();
        let title = self
            .archive
            .scene_title(node)
            .filter(|t| !t.is_empty() && !chapter.contains(*t))
            .map(str::to_string);
        let mut top = 436.;
        if !date.is_empty() {
            label(f, "pause_scene_date".into(), &date, [36., top, 380., 46.], 32., WHITE, true);
            top += 50.;
        }
        if !chapter.is_empty() {
            label(f, "pause_scene_chapter".into(), &chapter, [36., top, 380., 30.], 19., [255, 255, 245, 235], false);
            top += 30.;
        }
        if let Some(title) = title {
            label(f, "pause_scene_title".into(), &title, [36., top, 380., 28.], 17., [255, 255, 245, 205], false);
        }
        f.rect([36., 566., 368., 1.], [1., 1., 0.96, 0.28]);
        let japanese = self.settings.text_mode.primary() == FontTarget::Japanese;
        let speaker = self.resolve_node_names(
            node,
            if japanese { node.speaker_japanese() } else { node.speaker.as_str() },
            japanese,
        );
        let line = self.resolve_node_names(
            node,
            if japanese { node.japanese() } else { node.text.as_str() },
            japanese,
        );
        let mut quote_top = 580.;
        if !speaker.is_empty() {
            label(f, "pause_quote_speaker".into(), &speaker, [36., quote_top, 368., 26.], 16., [255, 255, 245, 215], true);
            quote_top += 28.;
        }
        let line = shorten(&line, 46);
        if !line.is_empty() {
            let rect = [36., quote_top, 368., 690. - quote_top];
            label(f, "pause_quote".into(), &line, rect, 18., [255, 255, 245, 240], false);
            let text = f.text.last_mut().unwrap();
            text.font = self.settings.text_mode.primary();
            text.clip = Some(rect);
        }
    }

    pub(super) fn switch_pause_sheet(&mut self, f: &mut Frame) {
        f.rect([0., 0., 1280., 720.], PAPER);
        self.pause_cover(f);

        label(f, "pause_heading".into(), "暂停片刻", [RIGHT_X, 44., 520., 54.], 36., INK, true);
        label(f, "pause_subtitle".into(), "故事会在这里等你。", [RIGHT_X, 100., 560., 28.], 16., QUIET, false);
        f.image([1082., 58., 150., 35.], crate::render::TITLE_WORDMARK_TEXTURE, 0.66);
        f.rect([RIGHT_X, 146., RIGHT_W, 1.], [0.25, 0.37, 0.31, 0.16]);

        let accent = color(ACCENT, 1.);
        let ink_tint = color([INK[0], INK[1], INK[2]], 1.);
        for (i, (name, note, glyph)) in ITEMS.into_iter().enumerate() {
            let rect = tile(i);
            let [x, y, w, h] = rect;
            let e = self.menu.emphasis[i].clamp(0., 1.);
            let radius = if i == 7 { h * 0.5 } else { 22. };
            // Card, then a faint rim that gives way to the filled focus.
            rounded_all_corners(f, rect, color([253, 255, 250], 0.97), radius, 0.);
            rounded_all_corners(f, rect, color([32, 105, 81], 0.16 * (1. - e)), radius, 1.2);
            if e > 0.002 {
                rounded_all_corners(f, rect, [accent[0], accent[1], accent[2], e], radius, 0.);
            }
            let text_ink = mix(INK, [255, 255, 255, 255], e);
            let note_ink = mix(QUIET, [222, 240, 232, 255], e);
            let icon_ink = mix_tint(ink_tint, [1., 1., 1., 1.], e);
            match i {
                0 => {
                    icon_stroked(f, glyph, x + 40., y + (h - 34.) * 0.5, 2.1, 2.6, icon_ink);
                    label(f, format!("pause_item{i}"), name, [x + 100., y + 18., 420., 42.], 30., text_ink, true);
                    label(f, format!("pause_note{i}"), note, [x + 100., y + 62., 420., 24.], 16., note_ink, false);
                    let hint = if cfg!(target_os = "horizon") { "B / 下滑" } else { "Esc" };
                    f.styled_text(
                        format!("pause_hint{i}"),
                        hint,
                        [x + w - 220., y + (h - 24.) * 0.5, 190., 24.],
                        15.,
                        note_ink,
                        TextStyle { right_aligned: true, ..Default::default() },
                    );
                }
                7 => {
                    icon_stroked(f, glyph, x + 30., y + (h - 26.) * 0.5, 1.5, 2.2, icon_ink);
                    label(f, format!("pause_item{i}"), name, [x + 70., y + (h - 32.) * 0.5, w - 90., 32.], 21., text_ink, true);
                }
                _ => {
                    icon_stroked(f, glyph, x + 26., y + 24., 1.9, 2.4, icon_ink);
                    label(f, format!("pause_item{i}"), name, [x + 26., y + 62., w - 40., 34.], 23., text_ink, true);
                    label(f, format!("pause_note{i}"), note, [x + 26., y + 94., w - 40., 22.], 15., note_ink, false);
                }
            }
            self.buttons.push(Button { rect, action: action(i) });
        }
        f.styled_text(
            "pause_footer_hint",
            "十字键选择 · A 确定",
            [RIGHT_X + 300., 606., RIGHT_W - 300., 28.],
            15.,
            QUIET,
            TextStyle { right_aligned: true, ..Default::default() },
        );
    }

    /// The game's dialogue band, drawn with the scene while a vertical page pushes it.
    /// Display only: it mirrors the reading band of `Ui::frame` and registers no buttons.
    pub(super) fn paint_pushed_game_band(&mut self, f: &mut Frame) {
        if self.hidden || matches!(self.view, View::Title) {
            return;
        }
        let opacity = self.director.state.window.opacity(self.director.now_ms);
        if opacity <= 0. {
            return;
        }
        let blocks = self.dialogue_blocks();
        if blocks.is_empty() {
            return;
        }
        let quad_start = f.quads.len();
        let text_start = f.text.len();
        let body_top = blocks[0].rect[1];
        let band_top = body_top - 16.;
        let band = [0.025, 0.065, 0.14, self.settings.window_opacity];
        f.vertical_gradient(
            [0., band_top - 36., 1280., 36.],
            [band[0], band[1], band[2], 0.],
            band,
        );
        f.rect([0., band_top, 1280., 720. - band_top], band);
        f.rect([80., band_top, 1120., 1.], [0.68, 0.79, 0.96, 0.28]);
        let node = self.engine.node();
        let speaker = self.dialogue_speaker(node);
        if !speaker.is_empty() {
            let name_size = 25. * self.font_preferences.size_scale(self.settings.text_mode.primary());
            let name_height = (name_size * 1.5).max(38.);
            let name_top = band_top - name_height - 4.;
            let base: f32 = if self.settings.text_mode.bilingual() { 330. } else { 200. };
            let units: f32 = speaker.chars().map(|ch| if ch.is_ascii() { 0.65 } else { 1. }).sum();
            let name_width = base.max(units * name_size / 0.92 + 23.);
            f.rect([80., name_top, name_width, name_height], [0.04, 0.10, 0.21, self.settings.window_opacity]);
            f.rect([80., name_top, 3., name_height], [0.70, 0.82, 0.97, 0.9]);
            f.text("push_speaker", speaker, [92., name_top, name_width - 23., name_height], name_size, [223, 235, 255, 255]);
            let text = f.text.last_mut().unwrap();
            text.font = self.settings.text_mode.primary();
            text.font_size_is_final = true;
        }
        let visible = if self.director.state.effects.message_clear {
            Some(0)
        } else if self.complete() {
            None
        } else {
            Some((self.message_seconds() * self.speed) as usize)
        };
        text::draw_blocks(f, "push_dialogue", &blocks, visible, [242, 246, 254, 255]);
        if cfg!(target_os = "horizon") {
            f.rect([80., 663., 1120., 1.], [0.68, 0.79, 0.96, 0.28]);
            let labels = [
                "历史",
                "时间线",
                "重听",
                if self.automatic { "停止自动" } else { "自动" },
                if self.is_fast_forwarding() { "停止快进" } else { "快进" },
                "存档",
                "读取",
                "设置",
                "菜单",
            ];
            let step = 104.;
            let left = 1248. - (step * labels.len() as f32 - 4.);
            for (i, name) in labels.into_iter().enumerate() {
                f.styled_text(
                    format!("push_bar{i}"),
                    name,
                    [left + i as f32 * step, 664. + (52. - 30.) * 0.5, 100., 30.],
                    20.,
                    [190, 209, 236, 255],
                    TextStyle { centered: true, ..Default::default() },
                );
            }
        }
        for quad in &mut f.quads[quad_start..] {
            quad.tint[3] *= opacity;
            quad.bottom_tint[3] *= opacity;
        }
        for text in &mut f.text[text_start..] {
            text.color[3] = (text.color[3] as f32 * opacity) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_tiles_are_large_separate_and_inside_the_canvas() {
        for i in 0..COUNT {
            let [x, y, w, h] = tile(i);
            assert!(w >= 48. && h >= 48., "tile {i} too small");
            assert!(x >= COVER[2] && x + w <= 1280. && y >= 0. && y + h <= 720.);
            for j in 0..i {
                let [a, b, c, d] = tile(j);
                assert!(x >= a + c || a >= x + w || y >= b + d || b >= y + h, "{i} overlaps {j}");
            }
            let center = (x + w * 0.5, y + h * 0.5);
            assert_eq!(tile_at(center), Some(i));
        }
    }

    #[test]
    fn dpad_walks_the_sheet_by_rows() {
        assert_eq!(step(0, GridDir::Down), 1);
        assert_eq!(step(1, GridDir::Down), 4);
        assert_eq!(step(3, GridDir::Down), 6);
        assert_eq!(step(6, GridDir::Down), 7);
        assert_eq!(step(7, GridDir::Down), 0);
        assert_eq!(step(0, GridDir::Up), 7);
        assert_eq!(step(5, GridDir::Up), 2);
        assert_eq!(step(1, GridDir::Left), 3);
        assert_eq!(step(3, GridDir::Right), 1);
        assert_eq!(step(0, GridDir::Right), 0);
        let mut selection = 0;
        for _ in 0..20 {
            selection = step(selection, GridDir::Down);
            assert!(selection < COUNT);
        }
        assert!(matches!(action(0), Action::Back));
        assert!(matches!(action(3), Action::Open(View::History)));
        assert!(matches!(action(7), Action::Open(View::TitleConfirm)));
    }

    #[test]
    fn focused_tile_is_filled_with_white_type() {
        let (mut ui, path) = super::super::super::tests::temporary_ui("pause-sheet-focus");
        ui.perform(Action::Jump("hill.question".into()));
        for selection in 0..COUNT {
            ui.menu.selection = selection;
            ui.menu.emphasis = [0.; 8];
            ui.menu.emphasis[selection] = 1.;
            ui.buttons.clear();
            let mut frame = Frame::default();
            ui.switch_pause_sheet(&mut frame);
            assert_eq!(ui.buttons.len(), COUNT);
            let label = frame
                .text
                .iter()
                .find(|t| t.id == format!("pause_item{selection}"))
                .unwrap();
            assert_eq!(label.color, [255, 255, 255, 255]);
            let filled = frame
                .quads
                .iter()
                .filter(|q| q.rect == tile(selection) && q.rounding[1] == 0.)
                .count();
            assert!(filled >= 2, "card and accent fill, no outline box");
            let other = (selection + 1) % COUNT;
            let label = frame
                .text
                .iter()
                .find(|t| t.id == format!("pause_item{other}"))
                .unwrap();
            assert_eq!(label.color, INK);
        }
        std::fs::remove_dir_all(path).ok();
    }
}
