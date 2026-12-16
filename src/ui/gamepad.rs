//! Controller routing, remapping and input presentation.
//!
//! Two stacks share this module, matching `clannad_remake::gamepad`: on the
//! desktop, SDL controllers with settings-page remapping (the `art` / `design`
//! submodules); on the Switch, the already-mapped action events from the
//! controller overlay stack, applied to the UI through the keyboard paths so
//! every screen keeps its own navigation. The shared `State` / `Control` and
//! the activity hooks exist on both, so shared UI code needs no `cfg`.
use super::{Action, HeldInput, Signal, Ui, View};
use clannad_remake::gamepad::{self as pad, Action as Pad, Button, Device, Event};
#[cfg(not(target_os = "horizon"))]
use clannad_remake::gamepad::{Direction, Family};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};
#[cfg(not(target_os = "horizon"))]
mod art;
#[cfg(not(target_os = "horizon"))]
mod design;
use winit::keyboard::{Key, NamedKey};

#[derive(Default)]
// The device/remap fields are desktop-only; they stay so shared UI code and
// the `State` shape are the same on the Switch.
#[cfg_attr(target_os = "horizon", allow(dead_code))]
pub(super) struct State {
    pub presentation: pad::Presentation,
    pub system_pad: bool,
    manual: bool,
    devices: BTreeMap<u32, Device>,
    active: Option<Device>,
    capture: Option<Pad>,
    pending: Option<(Pad, Button)>,
    selected: Option<Pad>,
    guard_confirm: bool,
    scroll_remainder: f32,
    pressed: BTreeSet<Button>,
    highlights: [f32; 12],
    painted_at: Option<Instant>,
}
#[derive(Clone, Debug)]
pub enum Control {
    Surface(bool),
    Follow,
    Capture(Pad),
    Cancel,
    Swap,
    Pick(Button),
    Icons,
}
impl Ui {
    fn controller_editing(&self) -> bool {
        self.controller.capture.is_some()
            || self.controller.pending.is_some()
            || self.inputs.edit.is_some()
            || self.panel.dragging.is_some()
            || self.panel.reset.is_some()
    }
    /// On the Switch, back is B in the default layout the guide page shows.
    #[cfg(target_os = "horizon")]
    pub(super) fn controller_back_hint(&self) -> Option<&'static str> {
        Some("B")
    }
    #[cfg(not(target_os = "horizon"))]
    pub(super) fn controller_back_hint(&self) -> Option<&'static str> {
        self.controller.presentation.gamepad.then(|| {
            let family = self
                .settings
                .gamepad
                .icon_family
                .or_else(|| self.controller.active.as_ref().map(|d| d.family))
                .unwrap_or_default();
            self.settings.gamepad.bindings[&Pad::Cancel].label(family)
        })
    }
    pub fn keyboard_activity(&mut self) {
        self.controller_leave_page();
        self.controller.presentation.keyboard_mouse();
        if !self.controller.manual && !self.controller_editing() && self.controller.system_pad {
            self.set_controller_surface(false);
        }
    }
    pub fn mouse_activity(&mut self) {
        // A mouse can edit a controller setting without changing the object being edited.
        if self.view == View::Settings && self.settings_tab == 4 && self.controller.system_pad {
            self.controller.manual = true;
        }
        self.controller.presentation.keyboard_mouse();
        if let Some(point) = self.controller.presentation.last_pointer() {
            self.pointer_moved(point);
        }
    }
    pub(super) fn controller_leave_page(&mut self) {
        if self.view != View::Settings || self.settings_tab != 4 {
            self.controller.manual = false;
            self.controller.capture = None;
            self.controller.pending = None;
            self.controller.guard_confirm = false;
        }
    }
    pub fn controller_key(&mut self, key: &Key) -> bool {
        self.controller_leave_page();
        if self.controller.pending.is_some() {
            if matches!(key, Key::Named(NamedKey::Enter)) {
                self.controller_control(Control::Swap);
            } else if matches!(key, Key::Named(NamedKey::Escape)) {
                self.controller_control(Control::Cancel);
            }
            return true;
        }
        if self.controller.capture.is_some() {
            if matches!(key, Key::Named(NamedKey::Escape)) {
                self.controller_control(Control::Cancel);
            }
            return true;
        }
        false
    }
    /// A settings popup/editor is open: L / R / Y must not switch tabs
    /// underneath it (reset / HD-import prompts, font dropdown and colour
    /// picker, binding and font-size editors, a slider drag).
    pub(super) fn settings_modal_open(&self) -> bool {
        self.panel.reset.is_some()
            || self.hd_import.prompt.is_some()
            || self.font_dropdown.is_some()
            || self.font_color_picker.is_some()
            || self.font_size_editor.is_some()
            || self.inputs.edit.is_some()
            || self.panel.dragging.is_some()
            || self.controller.capture.is_some()
            || self.controller.pending.is_some()
    }
    /// On the Switch the stick scroll has no pointer: a parked cursor
    /// (-1, -1) counts as inside the scrollable region instead of gating
    /// the wheel off. Desktop keeps its pointer gating.
    pub(super) fn cursor_parked(&self) -> bool {
        cfg!(target_os = "horizon") && self.cursor == (-1., -1.)
    }
    /// L/R on the Switch: move along the settings tab rail (left / right).
    /// Physical L / R (switch_input) and Y (Auto, below) both come through
    /// here, so the modal guard covers every tab-switch input.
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

    /// Views whose keyboard path handles PageUp / PageDown, so the
    /// shoulder buttons can page there. Title / Pause / Extras / End /
    /// confirm dialogs have no paging; sending the key would fall through
    /// to the user's keyboard bindings.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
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
    /// ZL / ZR on the Load page toggle the normal / auto (branch) archive
    /// tab, like Tab. Returns false when the toggle is unavailable (not
    /// Load, or a confirm prompt is up, where Tab would flip its answer),
    /// so switch_input only swallows the shoulder action when it applies.
    pub fn archive_tab_toggle(&mut self) -> bool {
        if self.view != View::Load || self.archive.confirming() {
            return false;
        }
        self.key_pressed(&Key::Named(NamedKey::Tab));
        true
    }
    pub fn archive_tab_available(&self) -> bool {
        self.view == View::Load && !self.archive.confirming()
    }

    /// A message from outside the UI, such as the controller or the system.
    pub fn show_notice(&mut self, text: impl Into<String>) {
        self.notify(text);
    }

    /// The Switch: action events already mapped by `gamepad::Mapper` (remapping
    /// lives in its overlay). Menus reuse the keyboard paths (arrows, Enter,
    /// Esc); the story screen gets the reading actions directly, independent
    /// of the keyboard bindings.
    #[cfg(target_os = "horizon")]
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
                    // R / ZR page down outside the story and Settings
                    // (archive, music, CG, achievements, import, review,
                    // history, timeline). In Load, a physical ZR
                    // press is intercepted in switch_input for the
                    // normal/auto tab toggle and never reaches here.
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
                    // While reading (no choice on screen) the d-pad is the
                    // old bottom button bar: history / replay / timeline /
                    // fast-forward toggle. A fresh press only — repeats
                    // fall through to the `repeat` arm below and do
                    // nothing. With a choice up, and in every menu, the
                    // directions keep their arrow-key meaning.
                    Pad::Up if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Open(View::History))
                    }
                    Pad::Down if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Replay)
                    }
                    Pad::Left if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Open(View::Timeline))
                    }
                    Pad::Right if play && !repeat && !self.has_choices() => {
                        self.perform(Action::Skip)
                    }
                    // History: up / down move the row focus (A jumps to
                    // it, X replays its voice, Y favourites it) instead of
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
                    // Left / right page and adjust in menus; while reading they would roll back.
                    Pad::Left if !play => key(self, NamedKey::ArrowLeft),
                    Pad::Right if !play => key(self, NamedKey::ArrowRight),
                    _ if repeat => Signal::None,
                    Pad::Confirm if play && !self.has_choices() => self.perform(Action::Advance),
                    Pad::Confirm => key(self, NamedKey::Enter),
                    Pad::Back => key(self, NamedKey::Escape),
                    Pad::Menu if play => self.perform(Action::Open(View::Pause)),
                    Pad::Menu => key(self, NamedKey::Escape),
                    Pad::HideUi if play => self.perform(Action::ToggleDialogue),
                    // X is Space where Space does something a confirm
                    // does not: CG hold-to-compare / rotate, timeline
                    // details, legacy-import row toggle. History X
                    // replays the focused line's voice instead.
                    Pad::HideUi if self.view == View::History => self.controller_history_replay(),
                    Pad::HideUi
                        if matches!(
                            self.view,
                            View::CgGallery | View::Timeline | View::LegacyImport
                        ) =>
                    {
                        key(self, NamedKey::Space)
                    }
                    Pad::Backlog if play => self.perform(Action::Open(View::History)),
                    // L pages up outside the story and Settings (history
                    // included: L no longer closes it, B does). Settings
                    // tabs are stepped by the physical L / R buttons in
                    // switch_input, so Backlog must not step here too
                    // (two-tab jump); Y (Auto) keeps stepping as the
                    // non-shoulder alternative, guarded against popups in
                    // settings_tab_step.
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
                    // CG gallery pickers are pointer buttons upstream; give
                    // the pad a way in: Y = scope (unlocked / all),
                    // Minus = version (redrawn / original). Inside the
                    // picker, up/down + A / B already work via keys.
                    Pad::Auto if self.view == View::CgGallery => {
                        self.gallery_control(super::cg_gallery::Control::Open(
                            super::cg_gallery::Picker::Scope,
                        ));
                        Signal::None
                    }
                    Pad::QuickSave if self.view == View::CgGallery => {
                        self.gallery_control(super::cg_gallery::Control::Open(
                            super::cg_gallery::Picker::Version,
                        ));
                        Signal::None
                    }
                    Pad::Rewind if play => self.perform(Action::Rollback),
                    Pad::Auto if play => self.perform(Action::Auto),
                    // Minus: quick-save while reading and on the Save
                    // page, quick-load (with its confirm prompt) on Load.
                    Pad::QuickSave if play || self.view == View::Save => {
                        self.perform(Action::Save(0))
                    }
                    Pad::QuickSave if self.view == View::Load => self.perform(Action::Load(0)),
                    _ => Signal::None,
                }
            }
        }
    }
    #[cfg(not(target_os = "horizon"))]
    pub fn gamepad(&mut self, event: Event) -> Signal {
        self.controller_leave_page();
        match event {
            Event::Connected(device) => {
                self.notify(format!("已连接：{}", device.name));
                self.controller.devices.insert(device.id, device);
            }
            Event::Disconnected(device) => {
                self.release_input(HeldInput::Gamepad(device.id));
                self.controller.devices.remove(&device.id);
                if self
                    .controller
                    .active
                    .as_ref()
                    .is_some_and(|d| d.id == device.id)
                {
                    self.controller.active = None;
                    self.controller.pressed.clear();
                    self.controller.capture = None;
                    self.controller.pending = None;
                    let was_gamepad = self.controller.presentation.gamepad;
                    self.controller.presentation.keyboard_mouse();
                    if !self.controller.manual {
                        self.controller.system_pad = false;
                        self.panel.focus = None;
                    }
                    if was_gamepad {
                        self.automatic = false;
                        self.stop_skipping();
                        if self.view == View::Play {
                            self.perform(Action::Open(View::Pause));
                        }
                    }
                }
                self.notify(format!("{} 已断开，键鼠仍可操作", device.name));
            }
            Event::Reset => {
                self.controller.pressed.clear();
                self.inputs
                    .held
                    .retain(|source| !matches!(source, HeldInput::Gamepad(_)));
                self.set_skip_held(!self.inputs.held.is_empty());
            }
            Event::Active(device) => {
                if self
                    .controller
                    .active
                    .as_ref()
                    .is_some_and(|d| d.id != device.id)
                {
                    self.controller.pressed.clear();
                }
                self.controller.active = Some(device);
                self.controller.presentation.pad();
                // Park hover without changing keyboard focus or the real mouse anchor.
                self.cursor = (-1., -1.);
                self.menu.keyboard = true;
                if !self.controller.manual
                    && !self.controller_editing()
                    && !self.controller.system_pad
                {
                    self.set_controller_surface(true);
                    self.controller.guard_confirm =
                        self.view == View::Settings && self.settings_tab == 4;
                    self.panel.focus = self
                        .controller
                        .guard_confirm
                        .then_some(design::binding_rect(0));
                }
            }
            Event::Button {
                id,
                button,
                pressed,
            } => {
                if self.controller.active.as_ref().is_none_or(|d| d.id == id) {
                    if pressed {
                        self.controller.pressed.insert(button);
                    } else {
                        self.controller.pressed.remove(&button);
                    }
                }
                if !pressed {
                    if self.settings.gamepad.owner(button) == Some(Pad::Skip) {
                        self.release_input(HeldInput::Gamepad(id));
                    }
                    return Signal::None;
                }
                if self.controller.pending.is_some() {
                    match button {
                        Button::South => self.controller_control(Control::Swap),
                        Button::East => self.controller_control(Control::Cancel),
                        _ => {}
                    }
                    return Signal::None;
                }
                if self.controller.capture.is_some() {
                    self.capture_controller_button(button);
                    return Signal::None;
                }
                if self.inputs.edit.is_some() {
                    if button == Button::East {
                        self.edit_binding(super::bindings::BindingAction::Cancel);
                    }
                    return Signal::None;
                }
                let Some(action) = self.settings.gamepad.owner(button) else {
                    return Signal::None;
                };
                if std::mem::take(&mut self.controller.guard_confirm) && action == Pad::Confirm {
                    return Signal::None;
                }
                if self.view == View::Settings
                    && self.panel.reset.is_none()
                    && !self.settings_design.page.ready()
                    && action == Pad::Confirm
                {
                    return Signal::None;
                }
                let play = self.view == View::Play;
                match action {
                    Pad::Confirm if play && !self.director.choice_options().is_empty() => {
                        return self
                            .choice_key(&Key::Named(NamedKey::Enter))
                            .unwrap_or(Signal::None);
                    }
                    Pad::Confirm if play => return self.perform(Action::Advance),
                    Pad::Confirm => return self.key_pressed(&Key::Named(NamedKey::Enter)),
                    Pad::Cancel if play => return self.perform(Action::Open(View::Pause)),
                    Pad::Cancel => return self.key_pressed(&Key::Named(NamedKey::Escape)),
                    Pad::Pause if play => return self.perform(Action::Open(View::Pause)),
                    Pad::Pause => return self.key_pressed(&Key::Named(NamedKey::Escape)),
                    Pad::Hide if self.view == View::Load => return self.perform(Action::Continue),
                    Pad::Hide if play => return self.perform(Action::ToggleDialogue),
                    Pad::Auto if self.view == View::Load => return self.key_pressed(&Key::Named(NamedKey::Tab)),
                    Pad::QuickSave if self.view == View::Load => return self.perform(Action::PickArchive(0)),
                    Pad::Auto if play => return self.perform(Action::Auto),
                    Pad::Backlog if play => return self.perform(Action::Open(View::History)),
                    Pad::Replay if play => return self.perform(Action::Replay),
                    Pad::Rollback if play => return self.perform(Action::Rollback),
                    Pad::QuickSave if play || self.view == View::Save => return self.perform(Action::Save(0)),
                    Pad::Skip if play => {
                        self.inputs.held.insert(HeldInput::Gamepad(id));
                        self.set_skip_held(true);
                    }
                    Pad::Replay if self.view == View::History => {
                        return self.controller_history_replay();
                    }
                    Pad::Rollback | Pad::Skip if self.view == View::Timeline => {
                        return self.perform(Action::Timeline(super::timeline::Control::Zoom(
                            if action == Pad::Skip { 1.2 } else { 1. / 1.2 },
                        )));
                    }
                    Pad::Backlog | Pad::Replay
                        if self.view == View::Settings && self.panel.reset.is_none() =>
                    {
                        let tabs = [0, 5, 1, 2, 3, 4];
                        let at = tabs
                            .iter()
                            .position(|&tab| tab == self.settings_tab)
                            .unwrap_or(0);
                        let at = (at + if action == Pad::Backlog { 5 } else { 1 }) % tabs.len();
                        return self.perform(Action::SettingsTab(tabs[at]));
                    }
                    Pad::Backlog | Pad::Replay if matches!(self.view, View::Save | View::Load) => {
                        return self.key_pressed(&Key::Named(if action == Pad::Backlog {
                            NamedKey::PageUp
                        } else {
                            NamedKey::PageDown
                        }));
                    }
                    _ => {}
                }
            }
            Event::Navigate(direction) => {
                if self.view == View::Settings
                    && self.panel.reset.is_none()
                    && !self.settings_design.page.ready()
                {
                    return Signal::None;
                }
                if self.controller.capture.is_some()
                    || self.controller.pending.is_some()
                    || self.inputs.edit.is_some()
                    || self.panel.dragging.is_some()
                {
                    return Signal::None;
                }
                self.controller.guard_confirm = false;
                if self.view == View::History
                    && matches!(direction, Direction::Up | Direction::Down)
                {
                    self.controller_history_move(if direction == Direction::Up { -1 } else { 1 });
                    return Signal::None;
                }
                let key = match direction {
                    Direction::Up => NamedKey::ArrowUp,
                    Direction::Down => NamedKey::ArrowDown,
                    Direction::Left => NamedKey::ArrowLeft,
                    Direction::Right => NamedKey::ArrowRight,
                };
                if self.view == View::Play {
                    if matches!(direction, Direction::Up | Direction::Down) {
                        return self.choice_key(&Key::Named(key)).unwrap_or(Signal::None);
                    }
                } else {
                    let previous_focus = self.panel.focus;
                    let signal = self.key_pressed(&Key::Named(key));
                    if matches!(self.view, View::Settings | View::Fonts)
                        && self.panel.focus != previous_focus
                    {
                        self.audio.play_menu_hover();
                    }
                    return signal;
                }
            }
            Event::Scroll(x, y) => {
                if self.controller_editing() {
                    return Signal::None;
                }
                match self.view {
                    View::Timeline => self.timeline.controller_pan(x, y),
                    View::History => {
                        return self.perform(Action::Scroll((-y * 52.).round() as i32));
                    }
                    View::Settings if self.settings_tab == 3 => {
                        return self.perform(Action::ScrollVoice(-y * 38.));
                    }
                    View::Settings | View::Fonts if self.font_dropdown.is_some() => {
                        self.controller.scroll_remainder -= y * 3.;
                        let steps = self.controller.scroll_remainder.trunc() as i32;
                        self.controller.scroll_remainder -= steps as f32;
                        if steps != 0 {
                            return self.perform(Action::FontDropdownScroll(steps));
                        }
                    }
                    View::Play | View::Settings | View::Fonts => {}
                    _ => {
                        self.controller.scroll_remainder += y;
                        let steps = self.controller.scroll_remainder.trunc();
                        self.controller.scroll_remainder -= steps;
                        if steps != 0. {
                            return self.wheel(steps);
                        }
                    }
                }
            }
        }
        Signal::None
    }
    #[cfg(not(target_os = "horizon"))]
    fn capture_controller_button(&mut self, button: Button) {
        let Some(action) = self.controller.capture else {
            return;
        };
        if self
            .settings
            .gamepad
            .owner(button)
            .is_some_and(|other| other != action)
        {
            self.controller.pending = Some((action, button));
        } else {
            self.settings.gamepad.assign(action, button);
            self.controller.capture = None;
            self.save_settings();
            self.notify("手柄按键已保存");
        }
    }
    /// On the Switch there is no settings-page remapping to control (the
    /// controller overlay owns it); only cancelling an edit is honoured, so
    /// shared callers can send `Control::Cancel` unconditionally.
    #[cfg(target_os = "horizon")]
    pub(super) fn controller_control(&mut self, control: Control) {
        if matches!(control, Control::Cancel) {
            self.controller.capture = None;
            self.controller.pending = None;
            self.controller.guard_confirm = false;
        }
    }
    #[cfg(not(target_os = "horizon"))]
    pub(super) fn controller_control(&mut self, control: Control) {
        if self.view != View::Settings || self.settings_tab != 4 {
            return;
        }
        match control {
            Control::Surface(pad) if !self.controller_editing() => {
                self.set_controller_surface(pad);
                self.controller.manual = true;
                self.panel.focus = None;
                self.controller.guard_confirm = false;
            }
            Control::Follow if !self.controller_editing() => {
                self.controller.manual = !self.controller.manual;
            }
            Control::Capture(action) if self.controller.pending.is_none() => {
                self.controller.guard_confirm = false;
                self.controller.manual = true;
                self.controller.capture = Some(action);
                self.controller.pending = None;
                self.controller.selected = Some(action);
                self.inputs
                    .held
                    .retain(|source| !matches!(source, HeldInput::Gamepad(_)));
                self.set_skip_held(!self.inputs.held.is_empty());
            }
            Control::Cancel => {
                self.controller.capture = None;
                self.controller.pending = None;
                self.controller.guard_confirm = false;
            }
            Control::Swap => {
                if let Some((action, button)) = self.controller.pending.take() {
                    self.settings.gamepad.assign(action, button);
                    self.controller.capture = None;
                    self.save_settings();
                    self.notify("已交换手柄按键");
                }
            }
            Control::Pick(button) if self.controller.pending.is_none() => {
                if self.controller.capture.is_some() {
                    self.capture_controller_button(button);
                } else {
                    self.controller.selected = self.settings.gamepad.owner(button);
                }
            }
            Control::Icons if !self.controller_editing() => {
                self.settings_design.page.begin();
                self.panel.focus = None;
                self.settings.gamepad.icon_family = match self.settings.gamepad.icon_family {
                    None => Some(Family::Xbox),
                    Some(Family::Xbox) => Some(Family::PlayStation),
                    Some(Family::PlayStation) => Some(Family::Nintendo),
                    Some(Family::Nintendo) => Some(Family::Generic),
                    Some(Family::Generic) => None,
                };
                self.save_settings();
            }
            _ => {}
        }
    }
    /// The Switch system page is the read-only controller guide instead.
    #[cfg(target_os = "horizon")]
    pub(in crate::ui) fn draw_input_selector(&mut self, _f: &mut crate::render::Frame) {}
    #[cfg(target_os = "horizon")]
    pub(in crate::ui) fn draw_gamepad_settings(&mut self, _f: &mut crate::render::Frame) {}
    fn set_controller_surface(&mut self, gamepad: bool) {
        if self.controller.system_pad != gamepad {
            if self.view == View::Settings && self.settings_tab == 4 {
                self.settings_design.page.begin();
            }
            self.controller.system_pad = gamepad;
            self.panel.focus = None;
        }
    }
}

#[cfg(all(test, not(target_os = "horizon")))]
mod tests {
    use super::*;
    #[test]
    fn pc_controller_atlas_has_complete_models_and_opaque_selected_keys() {
        let image =
            image::load_from_memory(include_bytes!("../../assets/ui/gamepad/controllers.png"))
                .unwrap()
                .to_rgba8();
        assert_eq!(image.dimensions(), (2048, 2048));
        for diagram in [&art::XBOX, &art::PLAYSTATION] {
            let actual: BTreeSet<_> = diagram.keys.iter().map(|key| key.button).collect();
            assert_eq!(actual, Button::ALL.into_iter().collect());
            for sprite in
                std::iter::once(diagram.base).chain(diagram.keys.iter().map(|key| key.sprite))
            {
                let [x, y, w, h] = sprite.uv;
                assert!(w > 0. && h > 0. && x >= 0. && y >= 0. && x + w <= 1. && y + h <= 1.);
            }
            let south = diagram
                .keys
                .iter()
                .find(|key| key.button == Button::South)
                .unwrap();
            let [x, y, w, h] = south.sprite.uv;
            let pixel =
                image.get_pixel(((x + w / 2.) * 2048.) as u32, ((y + h / 2.) * 2048.) as u32);
            assert_eq!(
                pixel.0,
                [40, 115, 79, 255],
                "Selected keys must use the solid green highlight"
            );
        }
    }

    #[test]
    fn pc_controller_native_diagrams_pick_the_right_key_and_sliders_persist() {
        use crate::render::GAMEPAD_TEXTURE;
        use crate::ui::settings_input::SliderTarget;
        use winit::event::MouseButton;
        let (mut ui, directory) = super::super::tests::temporary_ui("pc-controller-native");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(4));
        ui.controller_control(Control::Surface(true));
        ui.frame();
        ui.menu.tick(1000, false);
        ui.settings_design.tick(1000, false);
        for family in [Family::Xbox, Family::PlayStation] {
            ui.settings.gamepad.icon_family = Some(family);
            ui.frame();
            let diagram = if family == Family::PlayStation {
                &art::PLAYSTATION
            } else {
                &art::XBOX
            };
            for button in [
                Button::LeftTrigger,
                Button::LeftShoulder,
                Button::RightTrigger,
                Button::RightShoulder,
            ] {
                ui.frame();
                let rect = ui
                    .buttons
                    .iter()
                    .find_map(|hit| {
                        matches!(hit.action,Action::Controller(Control::Pick(b)) if b==button)
                            .then_some(hit.rect)
                    })
                    .unwrap();
                ui.pointer_moved((rect[0] + rect[2] / 2., rect[1] + rect[3] / 2.));
                ui.mouse_released(MouseButton::Left, &[]);
                assert_eq!(ui.controller.selected, ui.settings.gamepad.owner(button));
                let frame = ui.frame();
                let key = diagram
                    .keys
                    .iter()
                    .find(|key| key.button == button)
                    .unwrap();
                assert!(frame.quads.iter().any(|q| q.texture == GAMEPAD_TEXTURE
                    && q.uv == key.sprite.uv
                    && q.tint[3] > 0.99));
            }
            ui.gamepad(Event::Active(Device {
                id: 77,
                name: "Native UI test".into(),
                family,
            }));
            ui.gamepad(Event::Button {
                id: 77,
                button: Button::LeftStick,
                pressed: true,
            });
            let frame = ui.frame();
            let key = diagram
                .keys
                .iter()
                .find(|key| key.button == Button::LeftStick)
                .unwrap();
            assert!(
                frame
                    .quads
                    .iter()
                    .any(|q| q.texture == GAMEPAD_TEXTURE && q.uv == key.sprite.uv)
            );
            assert_eq!(
                frame
                    .text
                    .iter()
                    .find(|t| t.id == "settings_return_key")
                    .unwrap()
                    .value,
                Button::East.label(family)
            );
            ui.gamepad(Event::Button {
                id: 77,
                button: Button::LeftStick,
                pressed: false,
            });
            assert!(
                !ui.frame()
                    .quads
                    .iter()
                    .any(|q| q.texture == GAMEPAD_TEXTURE && q.uv == key.sprite.uv)
            );
        }
        ui.controller_control(Control::Capture(Pad::Auto));
        ui.frame();
        let west = ui
            .buttons
            .iter()
            .find_map(|hit| {
                matches!(hit.action, Action::Controller(Control::Pick(Button::West)))
                    .then_some(hit.rect)
            })
            .unwrap();
        ui.pointer_moved((west[0] + west[2] / 2., west[1] + west[3] / 2.));
        ui.mouse_released(MouseButton::Left, &[]);
        assert_eq!(ui.controller.pending, Some((Pad::Auto, Button::West)));
        ui.frame();
        assert!(!ui.buttons.iter().any(|hit| matches!(
            hit.action,
            Action::Controller(Control::Pick(_) | Control::Capture(_))
        )));
        ui.controller_control(Control::Cancel);
        let keyboard = ui.settings.bindings.clone();
        for (target, expected) in [
            (SliderTarget::GamepadDeadzone, 0.6),
            (SliderTarget::GamepadScroll, 30.),
        ] {
            ui.frame();
            let rect = ui
                .panel
                .sliders
                .iter()
                .find(|hit| hit.target == target)
                .unwrap()
                .rect;
            ui.mouse_activity();
            ui.pointer_moved((rect[0] + rect[2] / 2., rect[1] + rect[3] / 2.));
            ui.slider_pressed();
            ui.keyboard_activity();
            assert!(ui.controller.system_pad);
            ui.pointer_moved((2000., rect[1] + rect[3] / 2.));
            assert!((ui.slider_value(target) - expected).abs() < 0.0001);
            assert!(ui.finish_slider());
        }
        let saved = crate::settings::Settings::load(&ui.settings_path).unwrap();
        assert!((saved.gamepad.deadzone - 0.6).abs() < 0.0001);
        assert_eq!(saved.gamepad.scroll_speed, 30.);
        assert_eq!(saved.bindings, keyboard);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn pc_controller_actions_are_independent_and_editing_stays_on_the_controller_surface() {
        let (mut ui, directory) = super::super::tests::temporary_ui("pc-controller");
        let device = Device {
            id: 42,
            name: "PC test controller".into(),
            family: Family::PlayStation,
        };
        ui.perform(Action::Jump("hill.sigh".into()));
        ui.settings
            .bindings
            .assign(crate::bindings::Shortcut::Pause, 0, "Q", true);
        ui.gamepad(Event::Active(device.clone()));
        ui.gamepad(Event::Button {
            id: 42,
            button: Button::East,
            pressed: true,
        });
        assert_eq!(ui.view, View::Pause);
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(4));
        ui.controller.system_pad = false;
        ui.gamepad(Event::Active(device.clone()));
        assert!(ui.controller.system_pad);
        ui.gamepad(Event::Button {
            id: 42,
            button: Button::South,
            pressed: true,
        });
        assert!(
            ui.controller.capture.is_none(),
            "The surface-switch press must not start capture"
        );
        ui.mouse_activity();
        assert!(ui.controller.system_pad && !ui.controller.presentation.gamepad);
        ui.controller_control(Control::Capture(Pad::Auto));
        ui.keyboard_activity();
        assert!(ui.controller.system_pad);
        ui.gamepad(Event::Button {
            id: 42,
            button: Button::West,
            pressed: true,
        });
        assert!(ui.controller.pending.is_some());
        ui.gamepad(Event::Button {
            id: 42,
            button: Button::South,
            pressed: true,
        });
        assert_eq!(ui.settings.gamepad.owner(Button::West), Some(Pad::Auto));
        assert_eq!(ui.settings.gamepad.owner(Button::North), Some(Pad::Hide));
        let keyboard = ui.settings.bindings.clone();
        ui.controller_control(Control::Capture(Pad::Replay));
        ui.perform(Action::RequestReset(
            super::super::settings_input::ResetScope::Page(4),
        ));
        assert!(ui.controller.capture.is_none());
        ui.gamepad(Event::Navigate(Direction::Right));
        ui.gamepad(Event::Button {
            id: 42,
            button: Button::South,
            pressed: true,
        });
        assert!(ui.panel.reset.is_none());
        assert_eq!(ui.settings.gamepad, pad::Config::default());
        assert_eq!(ui.settings.bindings, keyboard);
        ui.perform(Action::Jump("hill.sigh".into()));
        ui.gamepad(Event::Active(device.clone()));
        ui.automatic = true;
        ui.gamepad(Event::Button {
            id: 42,
            button: Button::RightTrigger,
            pressed: true,
        });
        assert!(ui.inputs.held.contains(&HeldInput::Gamepad(42)));
        ui.gamepad(Event::Disconnected(device));
        assert!(ui.inputs.held.is_empty());
        assert!(!ui.automatic);
        assert!(!ui.controller.presentation.gamepad);
        assert_eq!(ui.view, View::Pause);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn settings_tab_step_moves_exactly_one_tab() {
        // Regression: on the Switch the physical L / R buttons step the tab
        // rail in switch_input, so the Backlog / FastForward actions must not
        // step as well; each settings_tab_step call moves one tab only.
        let (mut ui, directory) = super::super::tests::temporary_ui("settings-tab-step");
        assert!(!ui.settings_tab_step(1), "no stepping outside Settings");
        ui.perform(Action::Open(View::Settings));
        let start = ui.settings_tab;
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
        // A popup (reset prompt) blocks L / R / Y tab switching.
        ui.perform(Action::RequestReset(
            super::super::settings_input::ResetScope::All,
        ));
        assert!(!ui.settings_tab_step(1));
        assert_eq!(ui.settings_tab, 0);
        let _ = std::fs::remove_dir_all(directory);
    }
}
