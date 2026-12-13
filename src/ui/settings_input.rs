//! Pointer capture, keyboard focus and scoped resets for settings surfaces.
use super::motion;
use super::settings::SettingChange;
use super::{Action, Button, Frame, Rect, Signal, Ui, View, contains};
use crate::{audio::AudioBus, settings::Settings};
use winit::keyboard::{Key, NamedKey};

pub(super) const SLIDER_END_INSET: f32 = 8.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SliderTarget {
    FontSize(crate::fonts::FontTarget),
    FontColor(crate::fonts::FontTarget, crate::fonts::FontColor, usize),
    TextSpeed,
    Opacity,
    Audio(AudioBus),
    Duck,
    Character(usize),
    GamepadDeadzone,
    GamepadScroll,
}
#[derive(Clone, Copy, Debug)]
pub enum ResetScope {
    Page(usize),
    Character(usize),
    Bindings,
    All,
}
#[derive(Clone, Copy)]
pub(super) struct SliderHit {
    pub rect: Rect,
    pub target: SliderTarget,
}
#[derive(Default)]
pub(super) struct PanelState {
    pub focus: Option<Rect>,
    pub sliders: Vec<SliderHit>,
    pub dragging: Option<SliderHit>,
    pub reset: Option<ResetScope>,
    shift: bool,
    ctrl: bool,
    /// Where the controller-focus highlight is drawn: eases toward `focus` so it glides
    /// between items instead of jumping.
    focus_shown: Option<Rect>,
    /// Fade of the focus highlight, 0..1.
    focus_amount: f32,
}
/// Controller/keyboard focus in the shared language: accent wash + left bar
/// (design::focus_wash) with a hairline accent rim so it also reads on a chip.
pub(super) fn focus_highlight(f: &mut Frame, rect: Rect, amount: f32, _row: bool) {
    use super::design;
    if amount <= 0. || rect[2] < 2. || rect[3] < 2. {
        return;
    }
    design::focus_wash(f, rect, amount, 1.);
    design::rounded(
        f,
        rect,
        design::tint(design::ACCENT, amount),
        design::RADIUS.min(rect[3] * 0.5),
        1.5,
    );
}
fn same_rect(a: Rect, b: Rect) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}

impl Ui {
    /// Older callers still focus a tab by its pre-redesign horizontal rail rect;
    /// translate that to the vertical rail so focus, highlight and keys agree.
    fn remap_tab_focus(&mut self) {
        if let Some(focus) = self.panel.focus {
            for (tab, _) in super::settings::SETTINGS_TABS {
                if same_rect(focus, Self::settings_tab_hit_rect(tab)) {
                    self.panel.focus = Some(super::settings_design::settings_nav_hit_rect(tab));
                    return;
                }
            }
        }
    }
    pub fn set_settings_shift(&mut self, value: bool) {
        self.panel.shift = value;
    }
    pub fn set_settings_ctrl(&mut self, value: bool) {
        self.panel.ctrl = value;
    }
    pub(super) fn settings_ctrl(&self) -> bool {
        self.panel.ctrl
    }
    pub(super) fn slider_value(&self, target: SliderTarget) -> f32 {
        match target {
            SliderTarget::FontSize(target) => self.font_preferences.size(target),
            SliderTarget::FontColor(target, kind, channel) => {
                self.font_preferences.color(target, kind)[channel] as f32
            }
            SliderTarget::TextSpeed => self.settings.text_speed,
            SliderTarget::Opacity => self.settings.window_opacity,
            SliderTarget::Audio(bus) => self.settings.audio.volumes[bus.index()],
            SliderTarget::Duck => self.settings.audio.bgm_duck_volume,
            SliderTarget::Character(i) => self.settings.audio.character_volumes[i],
            SliderTarget::GamepadDeadzone => self.settings.gamepad.deadzone,
            SliderTarget::GamepadScroll => self.settings.gamepad.scroll_speed,
        }
    }
    pub(super) fn slider_change(target: SliderTarget, delta: f32) -> SettingChange {
        match target {
            SliderTarget::FontSize(target) => SettingChange::FontSize(target, delta),
            SliderTarget::FontColor(target, kind, channel) => {
                SettingChange::FontColor(target, kind, channel, delta)
            }
            SliderTarget::TextSpeed => SettingChange::TextSpeed(delta),
            SliderTarget::Opacity => SettingChange::WindowOpacity(delta),
            SliderTarget::Audio(bus) => SettingChange::AudioVolume(bus, delta),
            SliderTarget::Duck => SettingChange::DuckVolume(delta),
            SliderTarget::Character(i) => SettingChange::CharacterVolume(i, delta),
            SliderTarget::GamepadDeadzone => SettingChange::GamepadDeadzone(delta),
            SliderTarget::GamepadScroll => SettingChange::GamepadScroll(delta),
        }
    }
    pub(super) fn slider_range(target: SliderTarget) -> (f32, f32, f32) {
        if target == SliderTarget::GamepadDeadzone {
            (0.1, 0.6, 0.01)
        } else if target == SliderTarget::GamepadScroll {
            (2., 30., 1.)
        } else if matches!(target, SliderTarget::FontSize(_)) {
            (crate::fonts::MIN_FONT_SIZE as f32, crate::fonts::MAX_FONT_SIZE as f32, 1.)
        } else if matches!(target, SliderTarget::FontColor(..)) {
            (0., 255., 1.)
        } else if matches!(target, SliderTarget::Character(_)) {
            (0., 2., 0.01)
        } else if target == SliderTarget::TextSpeed {
            (10., 120., 1.)
        } else {
            (0., 1., 0.01)
        }
    }
    pub fn slider_pressed(&mut self) {
        if !matches!(self.view, View::Settings | View::Fonts)
            || !self.menu.pointer_ready()
            || self.panel.reset.is_some()
        {
            return;
        }
        self.panel.dragging = self
            .panel
            .sliders
            .iter()
            .find(|s| {
                contains(
                    if s.target == SliderTarget::Opacity {
                        super::settings::settings_hit_rect(s.rect, 0., 0.)
                    } else {
                        s.rect
                    },
                    self.cursor,
                ) && (self.font_dropdown.is_none() || matches!(s.target, SliderTarget::FontSize(_)))
                    && (self.font_color_picker.is_none()
                        || matches!(s.target, SliderTarget::FontColor(..)))
            })
            .copied();
        if let Some(slider) = self
            .panel
            .dragging
            .filter(|s| matches!(s.target, SliderTarget::FontSize(_)))
        {
            self.panel.focus = Some(slider.rect);
        }
        self.drag_slider();
    }
    pub(super) fn drag_slider(&mut self) {
        if let Some(slider) = self.panel.dragging {
            let (min, max, step) = Self::slider_range(slider.target);
            // Inside the settings column the track was mapped by CONTENT_SX, so
            // its end inset shrank with it; the standalone fonts page is unmapped.
            let inset = if self.view == View::Settings {
                SLIDER_END_INSET * super::settings_design::CONTENT_SX
            } else {
                SLIDER_END_INSET
            };
            let fraction = ((self.cursor.0 - slider.rect[0] - inset)
                / (slider.rect[2] - 2. * inset))
                .clamp(0., 1.);
            let value = ((min + fraction * (max - min)) / step).round() * step;
            if (value - self.slider_value(slider.target)).abs() > 0.0001 {
                self.change_setting(Self::slider_change(
                    slider.target,
                    value - self.slider_value(slider.target),
                ));
            }
        }
    }
    pub fn finish_slider(&mut self) -> bool {
        let Some(dragging) = self.panel.dragging.take() else {
            return false;
        };
        if matches!(
            dragging.target,
            SliderTarget::FontColor(..) | SliderTarget::FontSize(_)
        ) {
            self.save_font_preferences();
        } else {
            self.save_settings();
        }
        true
    }
    pub(super) fn settings_key(&mut self, key: &Key) -> Option<Signal> {
        if self.hd_import.prompt.is_some() || self.panel.reset.is_some() {
            self.menu.keyboard = true;
        }
        if self.hd_import.prompt.is_some() && matches!(key, Key::Named(NamedKey::PageUp | NamedKey::PageDown)) {
            let delta = if matches!(key, Key::Named(NamedKey::PageUp)) { -1 } else { 1 };
            self.hd_control(super::hd_import::Control::Page(delta));
            return Some(Signal::None);
        }
        if let Some(signal) = self.font_size_key(key) {
            return Some(signal);
        }
        if self.capture_key(key) {
            return Some(Signal::None);
        }
        if self.font_color_picker.is_some() && matches!(key, Key::Named(NamedKey::Escape)) {
            self.perform(Action::CloseFontColor);
            return Some(Signal::None);
        }
        if self.font_dropdown.is_some() {
            if matches!(key, Key::Named(NamedKey::Tab)) {
                if !self.font_search_active() && !self.panel.shift {
                    self.focus_font_search();
                    return Some(Signal::None);
                }
                self.font_dropdown = None;
            } else {
                return self.font_dropdown_key(key).or(Some(Signal::None));
            }
        }
        if self.view == View::Settings && self.settings_tab == 3 && self.panel.reset.is_none() {
            if matches!(key, Key::Named(NamedKey::PageUp | NamedKey::PageDown)) {
                self.perform(Action::ScrollVoice(
                    if matches!(key, Key::Named(NamedKey::PageUp)) {
                        -38.
                    } else {
                        38.
                    },
                ));
                return Some(Signal::None);
            }
        }
        self.remap_tab_focus();
        // A fresh frame makes focus/hit targets agree even with rapid key events.
        self.frame();
        let mut controls = self.buttons.clone();
        // Focus is stored in panel coordinates; hit targets follow the moving panel.
        for button in &mut controls {
            button.rect = self.menu.local_rect(false, button.rect);
        }
        controls.retain(|button| !matches!(button.action, Action::Ignore));
        controls.retain(|button| {
            !(matches!(button.action, Action::CloseFontColor) && button.rect[2] > 1200.)
        });
        // Tab rail first (in rail order), then the content column top-to-bottom:
        // geometric sorting alone would zigzag between rail and rows.
        let tab_order = |button: &Button| match button.action {
            Action::SettingsTab(tab) => super::settings::SETTINGS_TABS
                .iter()
                .position(|&(id, _)| id == tab)
                .unwrap_or(usize::MAX),
            _ => usize::MAX,
        };
        controls.sort_by(|a, b| {
            tab_order(a)
                .cmp(&tab_order(b))
                .then(a.rect[1].total_cmp(&b.rect[1]))
                .then(a.rect[0].total_cmp(&b.rect[0]))
        });
        controls.dedup_by(|a, b| a.rect == b.rect);
        if matches!(key, Key::Named(NamedKey::Escape)) {
            let action = if self.view == View::Settings && self.panel.reset.is_none() {
                Action::ReturnFromSettings
            } else {
                Action::Back
            };
            return Some(self.perform(action));
        }
        let current = self
            .panel
            .focus
            .and_then(|r| controls.iter().position(|b| same_rect(b.rect, r)));
        match key {
            Key::Named(NamedKey::Tab) => {
                if !controls.is_empty() {
                    let index = match current {
                        Some(i) if self.panel.shift => (i + controls.len() - 1) % controls.len(),
                        Some(i) => (i + 1) % controls.len(),
                        None if self.panel.shift => controls.len() - 1,
                        None => 0,
                    };
                    self.panel.focus = Some(controls[index].rect);
                }
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                if let Some(i) = current {
                    return Some(self.perform(controls[i].action.clone()));
                }
                self.panel.focus = controls.first().map(|b| b.rect);
            }
            Key::Named(
                NamedKey::ArrowLeft | NamedKey::ArrowRight | NamedKey::Home | NamedKey::End,
            ) => {
                if let Some(i) = current
                    && let Action::Slider(target) = controls[i].action
                {
                    let (min, max, step) = Self::slider_range(target);
                    let old = self.slider_value(target);
                    let next = match key {
                        Key::Named(NamedKey::Home) => min,
                        Key::Named(NamedKey::End) => max,
                        Key::Named(NamedKey::ArrowLeft) => old - step,
                        _ => old + step,
                    }
                    .clamp(min, max);
                    return Some(self.change_setting(Self::slider_change(target, next - old)));
                }
                self.move_settings_focus(&controls, key);
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) => {
                self.move_settings_focus(&controls, key)
            }
            _ if self.panel.reset.is_some() || self.hd_import.prompt.is_some() => {}
            _ => return None,
        }
        Some(Signal::None)
    }
    fn move_settings_focus(&mut self, controls: &[Button], key: &Key) {
        let Some(rect) = self.panel.focus else {
            self.panel.focus = controls.first().map(|b| b.rect);
            return;
        };
        let center = |r: Rect| (r[0] + r[2] / 2., r[1] + r[3] / 2.);
        let (x, y) = center(rect);
        let direction = match key {
            Key::Named(NamedKey::ArrowLeft) => (-1., 0.),
            Key::Named(NamedKey::ArrowRight) => (1., 0.),
            Key::Named(NamedKey::ArrowUp) => (0., -1.),
            Key::Named(NamedKey::ArrowDown) => (0., 1.),
            _ => return,
        };
        self.panel.focus = controls
            .iter()
            .filter_map(|b| {
                let (bx, by) = center(b.rect);
                let along = (bx - x) * direction.0 + (by - y) * direction.1;
                let across = ((bx - x) * direction.1 - (by - y) * direction.0).abs();
                (along > 1.).then_some((along + across * 4., b.rect))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, r)| r)
            .or(Some(rect));
    }
    /// L / R on the controller: the previous / next settings tab, wrapping around.
    /// Returns whether the tab changed hands (false outside the settings page or while a
    /// dialog, picker or key capture owns the input).
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub fn settings_tab_step(&mut self, step: isize) -> bool {
        if self.view != View::Settings
            || self.panel.reset.is_some()
            || self.panel.dragging.is_some()
            || self.font_color_picker.is_some()
            || self.inputs.edit.is_some()
        {
            return false;
        }
        let tabs = super::settings::SETTINGS_TABS;
        let count = tabs.len() as isize;
        let position = tabs
            .iter()
            .position(|&(id, _)| id == self.settings_tab)
            .unwrap_or(0) as isize;
        let next = tabs[(position + step).rem_euclid(count) as usize].0;
        self.perform(Action::SettingsTab(next));
        true
    }
    /// The live focus target, when it is one of this frame's controls.
    fn settings_focus_target(&self) -> Option<Rect> {
        if !matches!(self.view, View::Settings | View::Fonts) || self.panel.reset.is_some() {
            return None;
        }
        let focus = self.panel.focus?;
        let mapped = super::settings::SETTINGS_TABS
            .iter()
            .find(|&&(tab, _)| same_rect(focus, Self::settings_tab_hit_rect(tab)))
            .map(|&(tab, _)| super::settings_design::settings_nav_hit_rect(tab))
            .unwrap_or(focus);
        Some(mapped).filter(|&rect| self.buttons.iter().any(|b| same_rect(b.rect, rect)))
    }
    /// Eases the focus highlight toward its target (position and fade).
    pub(super) fn tick_settings_focus(&mut self, delta: u64) {
        let animated = !self.settings.no_window_animation;
        match self.settings_focus_target() {
            Some(target) => {
                let shown = self.panel.focus_shown.get_or_insert(target);
                // A fresh highlight appears in place; a moving one glides.
                if self.panel.focus_amount <= 0.01 {
                    *shown = target;
                }
                for (value, goal) in shown.iter_mut().zip(target) {
                    *value = motion::focus_blend(*value, goal, delta as f32, animated);
                }
                self.panel.focus_amount =
                    motion::focus_blend(self.panel.focus_amount, 1., delta as f32, animated);
            }
            None => {
                self.panel.focus_amount =
                    motion::focus_blend(self.panel.focus_amount, 0., delta as f32, animated);
                if self.panel.focus_amount < 0.01 {
                    self.panel.focus_amount = 0.;
                    self.panel.focus_shown = None;
                }
            }
        }
    }
    pub(super) fn draw_settings_overlay(&mut self, f: &mut Frame) {
        if !matches!(self.view, View::Settings | View::Fonts) {
            return;
        }
        if self.hd_import.prompt.is_some() {
            self.draw_hd_confirmation(f);
            return;
        }
        if let Some(scope) = self.panel.reset {
            self.draw_reset_confirmation(f, scope);
            return;
        }
        let target = self.settings_focus_target();
        // Without ticks (tests, the first frame) the highlight sits on its target.
        let (rect, amount) = match (self.panel.focus_shown, target) {
            (Some(shown), _) if self.panel.focus_amount > 0. => (shown, self.panel.focus_amount),
            (_, Some(target)) => (target, 1.),
            _ => return,
        };
        focus_highlight(f, rect, amount, self.view == View::Settings);
    }
    pub(super) fn confirm_settings_reset(&mut self) -> Signal {
        let Some(scope) = self.panel.reset.take() else {
            return Signal::None;
        };
        self.panel.focus = None;
        let d = Settings::default();
        match scope {
            ResetScope::All => return self.perform(Action::ResetSettings),
            ResetScope::Bindings => self.settings.bindings = d.bindings,
            ResetScope::Character(i) => {
                self.settings.audio.character_volumes[i] = 1.;
                self.settings.audio.character_enabled[i] = true;
            }
            ResetScope::Page(5) => {
                self.perform(Action::ResetFonts);
                self.settings.text_mode = d.text_mode;
            }
            ResetScope::Page(0) => {
                self.settings.fullscreen = d.fullscreen;
                self.settings.window_size = d.window_size;
                self.settings.transition_speed = d.transition_speed;
                self.settings.no_transition_animation = d.no_transition_animation;
                self.settings.no_window_animation = d.no_window_animation;
                self.settings.click_skip_transitions = d.click_skip_transitions;
                self.settings.window_opacity = d.window_opacity;
                self.settings.reduce_cpu = d.reduce_cpu;
                self.settings.hd_art = d.hd_art;
                self.cancel_artwork_selection();
            }
            ResetScope::Page(1) => {
                self.reveal_all |= self.complete();
                self.settings.text_speed = d.text_speed;
                self.settings.text_mode = d.text_mode;
                self.settings.instant_text = d.instant_text;
                self.settings.auto_speed = d.auto_speed;
                self.settings.skip_unread = d.skip_unread;
                self.settings.wheel_advance = d.wheel_advance;
                self.settings.show_date = d.show_date;
                self.settings.audio.continue_voice = d.audio.continue_voice;
            }
            ResetScope::Page(2) => {
                self.settings.audio.volumes = d.audio.volumes;
                self.settings.audio.enabled = d.audio.enabled;
                self.settings.audio.bgm_ducking = d.audio.bgm_ducking;
                self.settings.audio.bgm_duck_volume = d.audio.bgm_duck_volume;
                self.settings.audio.mute_unfocused = d.audio.mute_unfocused;
            }
            ResetScope::Page(3) => {
                self.settings.audio.character_volumes = d.audio.character_volumes;
                self.settings.audio.character_enabled = d.audio.character_enabled;
            }
            ResetScope::Page(4) if self.controller.system_pad => self.settings.gamepad = d.gamepad,
            ResetScope::Page(_) => self.settings.bindings = d.bindings,
        }
        self.apply_settings();
        self.save_settings();
        self.notify("已恢复默认设置");
        if matches!(scope, ResetScope::Page(0)) {
            Signal::ApplyWindowSettings
        } else {
            Signal::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::temporary_ui;
    use super::*;
    use crate::fonts::FontTarget;

    #[test]
    fn reset_dialog_defaults_to_cancel_and_blocks_underlying_actions() {
        let (mut ui, path) = temporary_ui("reset-dialog");
        ui.perform(Action::Open(View::Settings));
        ui.change_setting(SettingChange::TextSpeed(20.));
        let before = ui.settings.clone();
        ui.perform(Action::RequestReset(ResetScope::All));
        ui.frame();
        assert!(
            ui.buttons
                .iter()
                .all(|b| matches!(b.action, Action::CancelReset | Action::ConfirmReset))
        );
        ui.settings_key(&Key::Named(NamedKey::Enter));
        assert!(ui.panel.reset.is_none());
        assert_eq!(ui.settings, before);
        ui.perform(Action::RequestReset(ResetScope::All));
        ui.settings_key(&Key::Named(NamedKey::Escape));
        assert_eq!(ui.view, View::Settings);
        assert_eq!(ui.settings, before);
        ui.perform(Action::ConfirmReset); // No pending request is inert.
        assert_eq!(ui.settings, before);
        ui.perform(Action::RequestReset(ResetScope::All));
        ui.perform(Action::ConfirmReset);
        assert_eq!(ui.settings, Settings::default());
        assert_eq!(Ui::new(path.clone()).unwrap().settings, Settings::default());
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn page_reset_preserves_other_pages_fonts_and_story() {
        let (mut ui, path) = temporary_ui("scoped-reset");
        ui.perform(Action::Jump("hill.question".into()));
        let story = ui.director.snapshot();
        ui.change_setting(SettingChange::AudioVolume(AudioBus::Music, 0.2));
        ui.change_setting(SettingChange::CharacterVolume(0, -0.4));
        ui.change_setting(SettingChange::ContinueVoice);
        ui.change_setting(SettingChange::TextSpeed(30.));
        ui.font_preferences.game_bold = true;
        ui.perform(Action::RequestReset(ResetScope::Page(2)));
        ui.perform(Action::ConfirmReset);
        assert_eq!(ui.settings.audio.volumes, Settings::default().audio.volumes);
        assert_eq!(ui.settings.text_speed, 57.);
        assert!((ui.settings.audio.character_volumes[0] - 0.6).abs() < 0.001);
        assert!(ui.settings.audio.continue_voice);
        assert!(ui.font_preferences.game_bold);
        assert_eq!(ui.director.snapshot(), story);
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn drag_updates_live_clamps_and_saves_once_on_release() {
        let (mut ui, path) = temporary_ui("slider-capture");
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(2));
        ui.settings_design.tick(400, true);
        ui.save_settings();
        let disk = std::fs::read(&ui.settings_path).unwrap();
        ui.frame();
        let slider = *ui
            .panel
            .sliders
            .iter()
            .find(|s| s.target == SliderTarget::Audio(AudioBus::Music))
            .unwrap();
        ui.pointer_moved((slider.rect[0] + slider.rect[2] / 2., slider.rect[1] + 18.));
        ui.slider_pressed();
        assert!((ui.settings.audio.volumes[1] - 0.5).abs() < 0.001);
        assert_eq!(std::fs::read(&ui.settings_path).unwrap(), disk);
        ui.pointer_moved((2000., slider.rect[1]));
        assert_eq!(ui.settings.audio.volumes[1], 1.);
        ui.pointer_moved((-1., -1.)); // Leaving the window must not jump to zero.
        assert_eq!(ui.settings.audio.volumes[1], 1.);
        ui.pointer_moved((0., slider.rect[1]));
        assert_eq!(ui.settings.audio.volumes[1], 0.);
        assert!(ui.finish_slider());
        assert_eq!(
            Settings::load(&ui.settings_path).unwrap().audio.volumes[1],
            0.
        );
        assert!(!ui.finish_slider());
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn keyboard_reaches_tabs_sliders_fonts_and_returns_by_layer() {
        let (mut ui, path) = temporary_ui("settings-keyboard");
        ui.perform(Action::Open(View::Settings));
        // Reach the reading tab by focus, regardless of how many header controls precede it.
        for _ in 0..8 {
            ui.menu.tick(37, true);
            ui.settings_key(&Key::Named(NamedKey::Tab));
            if ui
                .panel
                .focus
                .is_some_and(|r| same_rect(r, super::super::settings_design::settings_nav_hit_rect(1)))
            {
                break;
            }
        }
        ui.settings_key(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.settings_tab, 1);
        ui.settings_design.tick(400, true);
        ui.frame();
        let slider = *ui
            .panel
            .sliders
            .iter()
            .find(|s| s.target == SliderTarget::TextSpeed)
            .unwrap();
        ui.panel.focus = Some(ui.menu.local_rect(false, slider.rect));
        ui.menu.tick(55, true);
        ui.settings_key(&Key::Named(NamedKey::ArrowRight));
        assert_eq!(ui.settings.text_speed, 28.);
        ui.settings_key(&Key::Named(NamedKey::End));
        assert_eq!(ui.settings.text_speed, 120.);
        ui.settings_key(&Key::Named(NamedKey::Home));
        assert_eq!(ui.settings.text_speed, 10.);
        ui.perform(Action::Open(View::Fonts));
        ui.set_available_fonts(vec!["Alternative".into()]);
        ui.settings_design.tick(400, true);
        ui.frame();
        let select = ui
            .buttons
            .iter()
            .find(|b| matches!(b.action, Action::FontDropdown(FontTarget::Game)))
            .unwrap()
            .rect;
        ui.panel.focus = Some(ui.menu.local_rect(false, select));
        ui.settings_key(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.font_dropdown, Some(FontTarget::Game));
        ui.settings_key(&Key::Named(NamedKey::End));
        ui.settings_key(&Key::Named(NamedKey::Enter));
        assert_eq!(ui.font_preferences.game, "Alternative");
        ui.settings_key(&Key::Named(NamedKey::Escape));
        assert_eq!(ui.view, View::Title);
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn preview_uses_current_scene_and_resets_keep_visible_text() {
        let (mut ui, path) = temporary_ui("preview-and-reset");
        ui.perform(Action::Jump("hill.question".into()));
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(440, true);
        let frame = ui.frame();
        // Preview sits in the content column (authored x=835, mapped right).
        assert!(frame.quads.iter().any(|q| q.rect[0] > 900.
            && q.texture == crate::render::scene_texture(clannad_remake::story::Scene::NagisaC)));
        for scope in [ResetScope::Page(1), ResetScope::All] {
            ui.reveal_all = false;
            ui.settings.instant_text = true;
            ui.director.now_ms = ui.director.state.message_started_ms;
            assert!(ui.complete());
            ui.perform(Action::RequestReset(scope));
            ui.perform(Action::ConfirmReset);
            assert!(!ui.settings.instant_text);
            assert!(ui.complete());
        }
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn shoulder_buttons_cycle_settings_tabs_in_rail_order_and_wrap() {
        let (mut ui, path) = temporary_ui("settings-shoulders");
        assert!(!ui.settings_tab_step(1)); // Not on the settings page.
        ui.perform(Action::Open(View::Settings));
        let order: Vec<usize> = super::super::settings::SETTINGS_TABS
            .iter()
            .map(|&(id, _)| id)
            .collect();
        assert_eq!(ui.settings_tab, order[0]);
        for &expected in order.iter().skip(1).chain(order.iter().take(1)) {
            assert!(ui.settings_tab_step(1));
            assert_eq!(ui.settings_tab, expected);
        }
        assert!(ui.settings_tab_step(-1));
        assert_eq!(ui.settings_tab, *order.last().unwrap());
        ui.perform(Action::RequestReset(ResetScope::All));
        assert!(!ui.settings_tab_step(1)); // A dialog owns the input.
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn selected_settings_controls_share_a_light_chip() {
        let (mut ui, path) = temporary_ui("settings-chip");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(5));
        let frame = ui.frame();
        let selected = frame
            .text
            .iter()
            .find(|text| text.id == "text_mode0")
            .unwrap();
        assert!(
            selected.color[0] < 90,
            "selected label stays dark on the cream chip: {:?}",
            selected.color
        );
        assert!(
            frame.quads.iter().any(|quad| {
                quad.shape == 4.
                    && quad.rounding[1] == 0.
                    && quad.tint[3] > 0.9
                    && quad.tint[0] > 0.85
                    && quad.tint[1] > 0.85
            }),
            "selected tab and segment use a near-white fill"
        );
        let target = ui
            .buttons
            .iter()
            .find(|button| matches!(button.action, Action::FontEditTarget(_)))
            .unwrap()
            .rect;
        ui.panel.focus = Some(target);
        let focused = ui.frame();
        assert!(
            focused
                .quads
                .iter()
                .any(|quad| quad.rounding[1] == 1.5),
            "focus is an accent rim plus wash around the control"
        );
        assert!(
            focused.quads.iter().all(|quad| {
                // (The segmented well is PAPER_DEEP, tint[0] ~0.855; a focus
                // band would be paper-white, tint[0] > 0.9.)
                !(quad.tint[0] > 0.9
                    && quad.tint[3] > 0.5
                    && quad.rect[2] > 600.
                    && quad.rect[3] < 80.)
            }),
            "focus is not a near-white band behind the label"
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn selection_fill_follows_the_ui_font_color() {
        use crate::fonts::FontColor;
        let (mut ui, path) = temporary_ui("settings-chip-contrast");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(5));
        ui.font_preferences
            .set_color(FontTarget::Ui, FontColor::Text, [245, 245, 240]);
        let light = ui.frame();
        let selected = light
            .text
            .iter()
            .find(|text| text.id == "text_mode0")
            .unwrap();
        assert!(
            selected.color[0] > 200,
            "a light UI color is authored on a dark chip: {:?}",
            selected.color
        );
        assert!(
            light.quads.iter().any(|quad| {
                quad.shape == 4.
                    && quad.rounding[1] == 0.
                    && quad.tint[3] > 0.9
                    && quad.tint[0] < 0.2
            }),
            "the selected segment is dark green under a light label"
        );
        ui.font_preferences
            .set_color(FontTarget::Ui, FontColor::Text, [24, 36, 30]);
        let dark = ui.frame();
        let selected = dark
            .text
            .iter()
            .find(|text| text.id == "text_mode0")
            .unwrap();
        assert!(
            selected.color[0] < 90,
            "a dark UI color is authored on a cream chip: {:?}",
            selected.color
        );
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn switch_selected_tab_and_return_button_keep_a_light_label_on_green() {
        use crate::fonts::FontColor;
        let (mut ui, path) = temporary_ui("switch-settings-readable");
        ui.perform(Action::Jump("hill.question".into()));
        ui.font_preferences
            .set_color(FontTarget::Ui, FontColor::Text, [250, 250, 248]);
        let mut frame = super::Frame::default();
        ui.draw_switch_tabs(&mut frame);
        let tab = frame
            .text
            .iter()
            .find(|text| text.id == "settings_tab0")
            .unwrap();
        assert!(
            tab.color[0] > 200,
            "selected tab label stays light: {:?}",
            tab.color
        );
        ui.buttons.clear();
        ui.draw_switch_return_button(&mut frame);
        let button = ui
            .buttons
            .iter()
            .find(|button| matches!(button.action, Action::ReturnFromSettings))
            .unwrap();
        assert!(button.rect[2] >= 200. && button.rect[3] >= 48.);
        let label = frame
            .text
            .iter()
            .find(|text| text.id == "settings_return")
            .unwrap();
        assert!(label.size >= 20.);
        assert!(label.color[0] > 200);
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn focus_highlight_glides_and_fades() {
        let (mut ui, path) = temporary_ui("settings-focus-glide");
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(440, true);
        ui.settings_design.tick(400, true);
        ui.frame();
        let first = super::super::settings_design::settings_nav_hit_rect(0);
        let second = super::super::settings_design::settings_nav_hit_rect(5);
        ui.panel.focus = Some(first);
        ui.tick_settings_focus(16);
        assert_eq!(ui.panel.focus_shown, Some(first));
        ui.panel.focus = Some(second);
        ui.tick_settings_focus(16);
        let shown = ui.panel.focus_shown.unwrap();
        assert!(shown[1] > first[1] && shown[1] < second[1]);
        for _ in 0..60 {
            ui.tick_settings_focus(16);
        }
        assert_eq!(ui.panel.focus_shown, Some(second));
        ui.panel.focus = None;
        for _ in 0..60 {
            ui.tick_settings_focus(16);
        }
        assert_eq!(ui.panel.focus_amount, 0.);
        assert_eq!(ui.panel.focus_shown, None);
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn scene_preset_does_not_disable_the_independent_window_animation() {
        let (mut ui, path) = temporary_ui("animation-preset");
        ui.change_setting(SettingChange::TransitionSpeed(2));
        assert!(ui.settings.no_transition_animation);
        assert!(!ui.settings.no_window_animation);
        assert_ne!(ui.settings.transition_speed, 2);
        ui.change_setting(SettingChange::TransitionSpeed(0));
        assert!(!ui.settings.no_transition_animation);
        std::fs::remove_dir_all(path).unwrap();
    }
}
