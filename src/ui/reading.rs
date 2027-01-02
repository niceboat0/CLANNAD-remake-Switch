//! Dialogue geometry and temporary toolbar. Times here use the UI clock;
//! the script clock can pause, seek or fast-forward independently.
use super::{Action, FontTarget, Frame, Ui, View, contains, text::LanguageBlock};

const EDGE: [f32; 4] = [0., 680., 1280., 40.];
const LAYOUT_MS: u64 = 240;

pub(super) struct State {
    layout: Option<Slide>,
    toolbar: Option<f32>,
    linger_ms: u64,
    hidden_amount: f32,
    pub(super) consumed_press: bool,
    /// Bottom button bar auto-hides (Switch: d-pad shortcuts replace it;
    /// a tap on the bottom edge reveals it for a few seconds).
    auto_hide: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            layout: None,
            toolbar: None,
            // The Switch shows the auto-hiding bar for a moment on entry;
            // desktop clean reading starts with it hidden, as before.
            linger_ms: if cfg!(target_os = "horizon") { 3000 } else { 0 },
            hidden_amount: 0.,
            consumed_press: false,
            auto_hide: cfg!(target_os = "horizon"),
        }
    }
}

struct Slide {
    // Top of text, primary line and continuation marker, in logical pixels.
    from: [f32; 3],
    to: [f32; 3],
    clean: bool,
    elapsed: u64,
}

impl Slide {
    fn position(&self) -> [f32; 3] {
        if self.elapsed >= LAYOUT_MS {
            return self.to;
        }
        // Match the preview's cubic-bezier(.35, .08, .2, 1) time curve.
        let progress = self.elapsed as f32 / LAYOUT_MS as f32;
        let mut t = progress;
        for _ in 0..5 {
            let x = t * (1.05 + t * (-1.5 + 1.45 * t));
            let dx = 1.05 + t * (-3. + 4.35 * t);
            t = (t - (x - progress) / dx).clamp(0., 1.);
        }
        let amount = t * (0.24 + t * (2.52 - 1.76 * t));
        std::array::from_fn(|i| self.from[i] + amount * (self.to[i] - self.from[i]))
    }
}

fn approach(value: f32, show: bool, step: f32) -> f32 {
    if show {
        (value + step).min(1.)
    } else {
        (value - step).max(0.)
    }
}

impl State {
    fn toolbar_auto_hide(&self, clean: bool) -> bool {
        clean || self.auto_hide
    }

    pub(super) fn toolbar_amount(&self, clean: bool) -> f32 {
        self.toolbar
            .unwrap_or(if self.toolbar_auto_hide(clean) && self.linger_ms == 0 {
                0.
            } else {
                1.
            })
    }

    pub(super) fn tick(&mut self, delta: u64, clean: bool, hidden: bool, animate: bool) {
        if let Some(layout) = &mut self.layout {
            layout.elapsed = layout.elapsed.saturating_add(delta).min(LAYOUT_MS);
        }
        self.linger_ms = self.linger_ms.saturating_sub(delta);
        if !self.toolbar_auto_hide(clean) || hidden {
            self.linger_ms = 0;
        }
        let shown = !self.toolbar_auto_hide(clean) || self.linger_ms > 0;
        let bar = self.toolbar.get_or_insert(if shown { 1. } else { 0. });
        *bar = approach(
            *bar,
            shown,
            if animate { delta as f32 / 200. } else { 1. },
        );
        self.hidden_amount = approach(
            self.hidden_amount,
            clean && hidden,
            if animate && clean {
                delta as f32 / 180.
            } else {
                1.
            },
        );
    }

    pub(super) fn visibility(&self, hidden: bool, clean: bool, animate: bool) -> f32 {
        if !clean || !animate {
            return if hidden { 0. } else { 1. };
        }
        let t = self.hidden_amount;
        1. - t * t * (3. - 2. * t)
    }

    pub(super) fn layout(
        &mut self,
        blocks: &mut [LanguageBlock],
        clean: bool,
        animate: bool,
    ) -> (f32, f32) {
        let target = [
            blocks[0].rect[1],
            blocks.last().unwrap().rect[1],
            if clean { 644. } else { 632. },
        ];
        let slide = self.layout.get_or_insert(Slide {
            from: target,
            to: target,
            clean,
            elapsed: LAYOUT_MS,
        });
        if !animate || (!clean && !slide.clean && slide.to != target) {
            slide.elapsed = LAYOUT_MS;
            slide.to = target;
        } else if slide.to != target {
            slide.from = slide.position();
            slide.to = target;
            slide.elapsed = 0;
        }
        slide.clean = clean;
        let [top, primary, marker] = slide.position();
        blocks[0].rect[1] = top;
        blocks.last_mut().unwrap().rect[1] = primary;
        (top - 16., marker)
    }
}

impl Ui {
    pub(super) fn reading_press(&mut self) -> bool {
        if self.view != View::Play
            || self.menu.closing()
            || self.hidden
            || !self.reading.toolbar_auto_hide(self.settings.clean_reading)
            || !contains(EDGE, self.cursor)
            || self.director.state.window.opacity(self.director.now_ms) <= 0.
        {
            return false;
        }
        // A stationary touch leaves the cursor at its last position. Only a new press
        // renews the timer. The reveal tap cannot activate a button on release.
        self.reading.linger_ms = 3000;
        !self.buttons.iter().any(|b| contains(b.rect, self.cursor))
    }

    pub(super) fn draw_reading_controls(&mut self, f: &mut Frame, band_top: f32) {
        let clean = self.settings.clean_reading;
        let auto_hide = self.reading.toolbar_auto_hide(clean);
        let t = self.reading.toolbar_amount(clean);
        if auto_hide && !self.hidden && (self.automatic || self.is_fast_forwarding()) {
            let (label, action) = if self.automatic {
                ("自动阅读", Action::Auto)
            } else {
                ("快进中", Action::Skip)
            };
            let width = (105. * f.fonts.size_scale(FontTarget::Ui)).max(108.);
            let rect = [1200. - width, band_top - 40., width, 34.];
            f.rect(rect, [0.022, 0.072, 0.15, 0.88]);
            f.rect([1198., rect[1], 2., 34.], [0.53, 0.7, 0.92, 0.92]);
            for dx in [11., 16.] {
                f.rect([rect[0] + dx, rect[1] + 11., 2., 12.], [0.75, 0.85, 1., 1.]);
            }
            self.reading_button(f, "reading_status", label, rect, action);
        }
        if t <= 0. || self.hidden {
            return;
        }
        let start = (f.quads.len(), f.text.len(), self.buttons.len());
        let alpha = 1. - (1. - t).powi(3);
        let offset = (1. - alpha) * 10.;
        let labels = [
            ("history", "历史", Action::Open(View::History)),
            ("timeline", "时间线", Action::Open(View::Timeline)),
            ("replay", "重听", Action::Replay),
            (
                "auto",
                if self.automatic {
                    "停止自动"
                } else {
                    "自动"
                },
                Action::Auto,
            ),
            (
                "skip",
                if self.is_fast_forwarding() {
                    "停止快进"
                } else {
                    "快进"
                },
                Action::Skip,
            ),
            ("save", "存档", Action::Open(View::Save)),
            ("load", "读取", Action::Open(View::Load)),
            ("preferences", "设置", Action::Open(View::Settings)),
            ("menu", "菜单", Action::Open(View::Pause)),
        ];
        f.rect([80., 688. + offset, 1120., 1.], [0.68, 0.79, 0.96, 0.15]);
        let button_width = 83.;
        let gap = 1.;
        let step = button_width + gap;
        let left = 1200. - (step * labels.len() as f32 - gap);
        for (i, (id, label, action)) in labels.into_iter().enumerate() {
            self.reading_button(
                f,
                id,
                label,
                [left + i as f32 * step, 689. + offset, button_width, 31.],
                action,
            );
        }
        if self.settings.show_date && self.director.state.date_visible() {
            f.game_text(
                "chapter",
                &self.director.state.date,
                [100., 691. + offset, 330., 28.],
                15.,
                [158, 184, 220, 255],
            );
        }
        if alpha < 1. {
            for quad in &mut f.quads[start.0..] {
                quad.tint[3] *= alpha;
                quad.bottom_tint[3] *= alpha;
            }
            for text in &mut f.text[start.1..] {
                text.color[3] = (text.color[3] as f32 * alpha).round() as u8;
            }
        }
        if auto_hide && (self.reading.linger_ms == 0 || t < 0.5) {
            self.buttons.truncate(start.2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::TextMode;
    use crate::settings::Settings;
    use crate::ui::{settings::SettingChange, settings_input::ResetScope, tests::temporary_ui};
    use winit::event::MouseButton;

    fn tick(ui: &mut Ui, ms: u64) {
        ui.reading.tick(
            ms,
            ui.settings.clean_reading,
            ui.hidden,
            !ui.settings.no_window_animation,
        );
    }
    fn row(frame: &Frame, id: &str) -> [f32; 4] {
        frame.text.iter().find(|t| t.id == id).unwrap().rect
    }

    #[test]
    fn compact_layout_interpolates_reverses_and_survives_reset() {
        let (mut ui, path) = temporary_ui("reading-mode");
        assert!(
            !serde_json::from_str::<Settings>("{}")
                .unwrap()
                .clean_reading
        );
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.tick(500);
        tick(&mut ui, 0);
        let first = ui.frame();
        let normal = row(&first, "dialogue")[1];
        let name = row(&first, "speaker")[1];
        ui.change_setting(SettingChange::CleanReading);
        assert!(Settings::load(&ui.settings_path).unwrap().clean_reading);
        assert_eq!(row(&ui.frame(), "dialogue")[1], normal);
        tick(&mut ui, 90);
        let middle = ui.frame();
        let partial = row(&middle, "dialogue")[1];
        assert!(partial > normal && partial < ui.dialogue_blocks()[0].rect[1]);
        assert!((row(&middle, "speaker")[1] - name - (partial - normal)).abs() < 0.01);
        ui.change_setting(SettingChange::CleanReading);
        assert_eq!(row(&ui.frame(), "dialogue")[1], partial);
        tick(&mut ui, 240);
        assert_eq!(row(&ui.frame(), "dialogue")[1], normal);
        ui.change_setting(SettingChange::CleanReading);
        ui.settings.no_window_animation = true;
        tick(&mut ui, 0);
        let compact = ui.frame();
        assert!(row(&compact, "dialogue")[1] > normal + 40.);
        assert!(!compact.text.iter().any(|t| t.id == "history"));
        ui.settings.no_window_animation = false;
        ui.settings.text_mode = TextMode::BilingualChinese;
        let start = ui.frame();
        // Bilingual names get a wider badge, but its origin must not jump.
        assert_eq!(row(&start, "speaker")[..2], row(&compact, "speaker")[..2]);
        assert!(row(&start, "speaker")[2] > row(&compact, "speaker")[2]);
        tick(&mut ui, 240);
        let bilingual = ui.frame();
        assert!(row(&bilingual, "speaker")[1] < row(&start, "speaker")[1]);
        assert!((row(&bilingual, "dialogue")[1] - row(&compact, "dialogue")[1]).abs() < 0.01);
        let secondary = row(&bilingual, "dialogue.secondary");
        assert!(secondary[1] + secondary[3] < row(&bilingual, "dialogue")[1]);
        ui.perform(Action::RequestReset(ResetScope::Page(1)));
        ui.perform(Action::ConfirmReset);
        assert!(!Settings::load(&ui.settings_path).unwrap().clean_reading);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn edge_tap_reveals_without_advancing_and_idle_cursor_does_not_hold_it_open() {
        let (mut ui, path) = temporary_ui("reading-edge");
        ui.settings.clean_reading = true;
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.director.tick(500);
        let bottom = 720.;
        tick(&mut ui, 1);
        let initial = ui.frame();
        assert!(
            !initial
                .text
                .iter()
                .any(|t| matches!(t.id.as_str(), "chapter" | "history"))
        );
        assert!(ui.buttons.is_empty());
        let before = ui.director.snapshot();
        ui.pointer_moved((900., bottom - 18.));
        tick(&mut ui, 200);
        ui.frame();
        assert!(ui.buttons.is_empty());
        ui.mouse_pressed(MouseButton::Left);
        tick(&mut ui, 100);
        let entering = ui.frame();
        let label = entering.text.iter().find(|t| t.id == "history").unwrap();
        assert!((1..255).contains(&label.color[3]));
        tick(&mut ui, 120);
        let expanded = ui.frame();
        ui.mouse_released(MouseButton::Left, &[]);
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.director.snapshot(), before);
        assert_eq!(ui.buttons.len(), 9);
        assert_eq!(row(&initial, "dialogue"), row(&expanded, "dialogue"));
        assert!(expanded.text.iter().any(|t| t.id == "chapter"));
        tick(&mut ui, 2500);
        ui.frame();
        // A second tap activates its intended control and refreshes the timeout.
        let [x, y, w, h] = row(&expanded, "auto");
        ui.pointer_moved((x + w / 2., y + h / 2.));
        ui.mouse_pressed(MouseButton::Left);
        ui.mouse_released(MouseButton::Left, &[]);
        assert!(ui.automatic);
        tick(&mut ui, 600);
        assert!(ui.frame().text.iter().any(|t| t.id == "history"));
        tick(&mut ui, 2600);
        assert!(!ui.frame().text.iter().any(|t| t.id == "history"));
        assert_eq!(ui.director.snapshot(), before);
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn bottom_bar_auto_hides_and_edge_tap_reveals_it() {
        let (mut ui, path) = temporary_ui("reading-auto-hide");
        ui.reading.auto_hide = true;
        ui.reading.linger_ms = 3000; // The Switch default.
        assert!(!ui.settings.clean_reading);
        ui.perform(Action::Jump("chapter1.00700".into()));
        ui.director.tick(500);
        tick(&mut ui, 1);
        assert!(ui.frame().text.iter().any(|t| t.id == "history"));
        tick(&mut ui, 3200);
        assert!(!ui.frame().text.iter().any(|t| t.id == "history"));
        ui.pointer_moved((900., 702.));
        ui.mouse_pressed(MouseButton::Left);
        tick(&mut ui, 250);
        assert!(ui.frame().text.iter().any(|t| t.id == "history"));
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn clean_mode_stop_and_restore_are_not_story_actions() {
        let (mut ui, path) = temporary_ui("reading-stop");
        ui.settings.clean_reading = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.tick(500);
        let before = ui.director.snapshot();
        ui.perform(Action::Auto);
        let [x, y, w, h] = row(&ui.frame(), "reading_status");
        ui.pointer_moved((x + w / 2., y + h / 2.));
        ui.mouse_pressed(MouseButton::Left);
        ui.mouse_released(MouseButton::Left, &[]);
        assert!(!ui.automatic);
        ui.perform(Action::Skip);
        assert!(ui.frame().text.iter().any(|t| t.id == "reading_status"));
        ui.toggle_dialogue();
        assert!(!ui.is_fast_forwarding());
        tick(&mut ui, 90);
        assert_eq!(
            ui.frame()
                .text
                .iter()
                .find(|t| t.id == "dialogue")
                .unwrap()
                .color[3],
            127
        );
        tick(&mut ui, 90);
        assert!(!ui.frame().text.iter().any(|t| t.id == "dialogue"));
        ui.perform(Action::Advance);
        assert!(!ui.hidden);
        assert_eq!(ui.director.snapshot(), before);
        std::fs::remove_dir_all(path).ok();
    }
}
