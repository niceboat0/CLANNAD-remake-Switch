//! Game-controller actions (clannad_remake::gamepad) applied to the UI. Menus reuse the
//! keyboard paths (arrows, Enter, Esc) so every screen keeps its own navigation; the story
//! screen gets the reading actions directly, independent of the keyboard bindings.
//!
//! The horizon routing restored from the previous Switch build (pad audit): settings
//! L / R tab stepping, story d-pad shortcuts, history row focus, shoulder paging,
//! X as Space, ZL / ZR archive-tab toggling and quick-load on the Load page. Where the
//! newer upstream routing gave those buttons picker shortcuts instead (CG scope /
//! person, timeline search / favourites filter), paging and Space win; the pickers
//! keep their on-screen (touch) entries, and the non-conflicting shortcuts
//! (Y = CG version / timeline shield, − = favourite, ZL = only-favourites /
//! unfinished) stay.
use super::{Action, HeldInput, Signal, Ui, View};
use super::cg_gallery::{Control as Gallery, Picker};
use super::timeline::Control as Timeline;
use clannad_remake::gamepad::{Action as Pad, Event};
use winit::keyboard::{Key, NamedKey};

impl Ui {
    /// A settings popup/editor is open: L / R / Y must not switch tabs underneath it
    /// (reset / HD-quality prompts, font dropdown and colour picker, font-size and
    /// binding editors, a slider drag, the art editor, the update overlay).
    pub(super) fn settings_modal_open(&self) -> bool {
        self.panel.overlay_open()
            || self.font_dropdown.is_some()
            || self.font_color_picker.is_some()
            || self.font_size_editor.is_some()
            || self.inputs.edit.is_some()
            || self.panel.dragging.is_some()
            || self.art_editor.is_some()
            || self.updates.open()
    }

    /// L / R on the Switch: move along the settings tab rail (left / right).
    /// Physical L / R (switch_input) and Y (Auto, below) both come through here,
    /// so the modal guard covers every tab-switch input.
    pub fn settings_tab_step(&mut self, step: isize) -> bool {
        if self.view != View::Settings || self.settings_modal_open() {
            return false;
        }
        let tabs = [0, 5, 1, 2, 3, 4];
        let at = tabs
            .iter()
            .position(|&tab| tab == self.settings_tab)
            .unwrap_or(0);
        let next = (at as isize + step).rem_euclid(tabs.len() as isize) as usize;
        self.perform(Action::SettingsTab(tabs[next]));
        true
    }

    /// True while the story waits on a choice (for the rumble cue).
    pub fn has_choices(&self) -> bool {
        self.view == View::Play && !self.director.choice_options().is_empty()
    }

    /// Views whose keyboard path handles PageUp / PageDown, so the shoulder
    /// buttons can page there. Title / Pause / Extras / End / Settings / confirm
    /// dialogs have no paging; sending the key would fall through to the user's
    /// keyboard bindings.
    fn page_turn_view(&self) -> bool {
        matches!(
            self.view,
            View::Save
                | View::Load
                | View::History
                | View::Continue
                | View::MusicRoom
                | View::CgGallery
                | View::Achievements
                | View::Timeline
                | View::LegacyImport
        )
    }

    /// ZL / ZR on the Load page toggle the normal / auto (branch) archive tab,
    /// like Tab. Returns false when the toggle is unavailable (not Load, or a
    /// confirm prompt is up, where Tab would flip its answer), so switch_input
    /// only swallows the shoulder action when it applies.
    pub fn archive_tab_toggle(&mut self) -> bool {
        if self.view != View::Load || self.archive.confirming() {
            return false;
        }
        self.key_pressed(&Key::Named(NamedKey::Tab));
        true
    }

    /// Screens whose zoom or long list only scrolls with a wheel: there the
    /// right stick's Y axis scrolls (zoom on the timeline maps) instead of
    /// mirroring the left stick. Other screens keep the mirror.
    pub fn wants_stick_scroll(&self) -> bool {
        self.art_editor.is_some()
            || self.updates.open()
            || matches!(self.view, View::Timeline | View::BookTimeline)
            || (matches!(self.view, View::Fonts | View::Settings) && self.font_dropdown.is_some())
    }

    pub fn archive_tab_available(&self) -> bool {
        self.view == View::Load && !self.archive.confirming()
    }

    /// A message from outside the UI, such as the controller or the system.
    pub fn show_notice(&mut self, text: impl Into<String>) {
        self.notify(text);
    }

    pub fn gamepad(&mut self, event: Event) -> Signal {
        let key = |ui: &mut Self, key: NamedKey| ui.key_pressed(&Key::Named(key));
        let play = self.view == View::Play;
        match event {
            Event::Scroll(lines) if !play => self.wheel(lines),
            Event::Scroll(_) | Event::Emergency => Signal::None,
            Event::Up(Pad::FastForward) => {
                self.release_input(HeldInput::Pad);
                Signal::None
            }
            Event::Up(Pad::HideUi) => {
                // X held in the CG gallery is hold-to-compare (Space).
                self.release_gallery_space();
                Signal::None
            }
            Event::Up(_) => Signal::None,
            Event::Down(Pad::FastForward) => {
                if play {
                    self.inputs.held.insert(HeldInput::Pad);
                    self.set_skip_held(true);
                    Signal::None
                } else if self.page_turn_view() {
                    // R / ZR page down outside the story and Settings. In Load,
                    // a physical ZR press is intercepted in switch_input for
                    // the normal/auto tab toggle and never reaches here.
                    key(self, NamedKey::PageDown)
                } else {
                    // Settings tabs are stepped by the physical L / R buttons
                    // in switch_input; stepping here too would jump two tabs.
                    Signal::None
                }
            }
            Event::Down(action) | Event::Repeat(action) => {
                let repeat = matches!(event, Event::Repeat(_));
                match action {
                    // While reading (no choice on screen) the d-pad is the old
                    // bottom button bar: history / replay / timeline.
                    // Right does nothing while reading (Parker: no d-pad
                    // fast-forward toggle; R / ZR held still fast-forwards). A fresh press only — repeats fall
                    // through to the `repeat` arm below and do nothing. With a
                    // choice up, and in every menu, the directions keep their
                    // arrow-key meaning.
                    Pad::Up if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Open(View::History))
                    }
                    Pad::Down if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Replay)
                    }
                    Pad::Left if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Open(View::Timeline))
                    }
                    // History: up / down move the row focus (A jumps to it,
                    // X replays its voice, Y favourites it) instead of
                    // scrolling the sheet; L / R page through it below.
                    Pad::Up if self.view == View::History => {
                        self.controller_history_move(-1);
                        Signal::None
                    }
                    Pad::Down if self.view == View::History => {
                        self.controller_history_move(1);
                        Signal::None
                    }
                    Pad::Up if !play || self.has_choices() => key(self, NamedKey::ArrowUp),
                    Pad::Down if !play || self.has_choices() => key(self, NamedKey::ArrowDown),
                    // Save / Load left / right move the slot focus (stick
                    // and d-pad share Pad::Left / Right); the archive only
                    // turns the page once the focus is at the page end.
                    // Shoulder L / R still page directly.
                    // Left / right adjust in menus; while reading they would
                    // roll back (the fresh-press arms above take them instead).
                    Pad::Left if !play => key(self, NamedKey::ArrowLeft),
                    Pad::Right if !play => key(self, NamedKey::ArrowRight),
                    _ if repeat => Signal::None,
                    Pad::Confirm if play && !self.has_choices() => self.perform(Action::Advance),
                    Pad::Confirm => key(self, NamedKey::Enter),
                    Pad::Back => key(self, NamedKey::Escape),
                    Pad::Menu if play => self.perform(Action::Open(View::Pause)),
                    Pad::Menu => key(self, NamedKey::Escape),
                    // X is Space where Space does something a confirm does
                    // not: CG hold-to-compare / rotate, timeline details,
                    // legacy-import row toggle. History X replays the
                    // focused line's voice instead.
                    Pad::HideUi if self.view == View::History => {
                        self.controller_history_replay()
                    }
                    Pad::HideUi
                        if matches!(
                            self.view,
                            View::CgGallery | View::Timeline | View::LegacyImport
                        ) =>
                    {
                        key(self, NamedKey::Space)
                    }
                    Pad::HideUi if self.view == View::Load => self.perform(Action::Continue),
                    Pad::HideUi if play => self.perform(Action::ToggleDialogue),
                    Pad::Backlog if play => self.perform(Action::Open(View::History)),
                    // L pages up outside the story and Settings (history
                    // included: L no longer closes it, B does). Settings tabs
                    // are stepped by the physical L / R buttons in
                    // switch_input, so Backlog must not step here too
                    // (two-tab jump); Y (Auto) keeps stepping as the
                    // non-shoulder alternative, guarded in settings_tab_step.
                    Pad::Backlog if self.page_turn_view() => key(self, NamedKey::PageUp),
                    Pad::Auto if self.view == View::History => {
                        self.controller_history_favorite();
                        Signal::None
                    }
                    Pad::Auto if matches!(self.view, View::Save | View::Load) => {
                        key(self, NamedKey::PageDown)
                    }
                    Pad::Auto if self.view == View::Settings => {
                        self.settings_tab_step(1);
                        Signal::None
                    }
                    // Non-conflicting picker shortcuts from the newer routing.
                    Pad::Auto if self.view == View::CgGallery => {
                        self.perform(Action::Gallery(Gallery::Open(Picker::Version)))
                    }
                    Pad::Auto if self.view == View::Timeline => {
                        self.perform(Action::Timeline(Timeline::Shield))
                    }
                    Pad::Auto if play => self.perform(Action::Auto),
                    Pad::QuickSave if self.view == View::Timeline => {
                        self.perform(Action::Timeline(Timeline::Favorite))
                    }
                    Pad::QuickSave if self.view == View::CgGallery => {
                        self.perform(Action::Gallery(Gallery::Favorite))
                    }
                    Pad::QuickSave if self.view == View::History => {
                        self.perform(Action::Timeline(Timeline::Favorites))
                    }
                    // Minus: quick-save while reading and on the Save page,
                    // quick-load (with its confirm prompt) on Load.
                    Pad::QuickSave if play || self.view == View::Save => {
                        self.perform(Action::Save(0))
                    }
                    Pad::QuickSave if self.view == View::Load => self.perform(Action::Load(0)),
                    Pad::Rewind if self.view == View::Timeline => {
                        self.perform(Action::Timeline(Timeline::Unfinished))
                    }
                    Pad::Rewind if self.view == View::CgGallery => {
                        self.perform(Action::Gallery(Gallery::OnlyFavorites))
                    }
                    Pad::Rewind if play => self.perform(Action::Rollback),
                    _ => Signal::None,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::temporary_ui;
    use super::*;

    #[test]
    fn settings_tab_step_moves_exactly_one_tab() {
        let (mut ui, path) = temporary_ui("settings-tab-step");
        ui.settings.no_window_animation = true;
        assert!(!ui.settings_tab_step(1), "no stepping outside Settings");
        ui.perform(Action::Open(View::Settings));
        let start = ui.settings_tab;
        // Rail order is [0, 5, 1, 2, 3, 4]; each call moves one tab only
        // (the Backlog / FastForward actions must not step as well).
        assert!(ui.settings_tab_step(1));
        assert_ne!(ui.settings_tab, start);
        assert!(ui.settings_tab_step(-1));
        assert_eq!(ui.settings_tab, start);
        // Wrapping backwards from the first rail tab lands on the last one.
        ui.perform(Action::SettingsTab(0));
        assert!(ui.settings_tab_step(-1));
        assert_eq!(ui.settings_tab, 4);
        assert!(ui.settings_tab_step(1));
        assert_eq!(ui.settings_tab, 0);
        assert!(ui.settings_tab_step(1));
        assert_eq!(ui.settings_tab, 5);
        // A popup (reset prompt) blocks L / R / Y tab switching.
        ui.perform(Action::SettingsTab(0));
        ui.perform(Action::RequestReset(
            super::settings_input::ResetScope::All,
        ));
        assert!(!ui.settings_tab_step(1));
        assert_eq!(ui.settings_tab, 0);
        std::fs::remove_dir_all(path).ok();
    }
}
