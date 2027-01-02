//! The Switch build's per-frame glue: controller -> UI (clannad_remake::gamepad), the remap
//! overlay, HD Rumble on choices, applet events (HOME, sleep, docking) and save commits.
use crate::{App, render::Frame};
use clannad_remake::gamepad::{
    Action as PadAction, Button, Config, Event, Mapper, Overlay, OverlayResult, Preset,
};
use clannad_remake::switch::{self, Pad};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

/// Docked framebuffer when `docked_1080p` is on (from the next launch).
pub const DOCKED_HD: (u32, u32) = (1920, 1080);
/// Commit the save data at least this often, for writers that do not commit themselves.
const COMMIT_EVERY: Duration = Duration::from_secs(20);
/// Idle frame pacing: this many identical presented frames in a row (~0.75 s at 60 fps) ...
const IDLE_AFTER_FRAMES: u32 = 45;
/// ... and no controller input for this long before the story screen drops to ~30 fps.
const IDLE_AFTER_INPUT: Duration = Duration::from_secs(2);

pub struct SwitchState {
    pad: Option<Pad>,
    mapper: Option<Mapper>,
    overlay: Option<Overlay>,
    config_path: PathBuf,
    epoch: Instant,
    choices_seen: bool,
    last_commit: Instant,
    /// Framebuffer size when it differs from winit's 1280x720 (docked 1080p).
    pub render_size: Option<(u32, u32)>,
    paused: bool,
    /// Physical ZL / ZR held last frame, for archive-tab toggle edges.
    prev_triggers: u32,
    /// Config the settings guide lines were built from.
    guide_cfg: Option<Config>,
    /// Last controller input (buttons or sticks), for idle frame pacing.
    last_input: Instant,
    /// Fingerprint of the last presented frame and how many presented frames in a row had it.
    last_frame: u64,
    same_frames: u32,
}

impl SwitchState {
    pub fn new() -> Self {
        Self {
            pad: None,
            mapper: None,
            overlay: None,
            config_path: switch::save_root().join("controller.json"),
            epoch: Instant::now(),
            choices_seen: false,
            last_commit: Instant::now(),
            render_size: None,
            paused: false,
            prev_triggers: 0,
            guide_cfg: None,
            last_input: Instant::now(),
            last_frame: 0,
            same_frames: 0,
        }
    }

    /// The remap overlay is up: touch (which arrives as mouse input) is
    /// swallowed in main.rs so taps cannot act on the game underneath.
    pub fn overlay_open(&self) -> bool {
        self.overlay.is_some()
    }

    /// Touch arrives in 1280x720 screen space; scale it to the framebuffer.
    pub fn touch_scale(&self) -> f64 {
        self.render_size.map_or(1., |(w, _)| w as f64 / 1280.)
    }

    /// After a frame was presented: counts identical frames for idle pacing.
    pub fn note_presented(&mut self, fingerprint: u64) {
        if fingerprint == self.last_frame {
            self.same_frames = self.same_frames.saturating_add(1);
        } else {
            self.last_frame = fingerprint;
            self.same_frames = 0;
        }
    }

    fn config(&self) -> Config {
        self.mapper.as_ref().map_or_else(|| Config::load(&self.config_path).0, |m| m.cfg.clone())
    }

    /// Before the renderer exists: picks the docked 1080p framebuffer when asked for.
    pub fn prepare_window(&mut self) {
        if self.config().docked_1080p
            && switch::docked()
            && switch::set_window_size(DOCKED_HD.0, DOCKED_HD.1)
        {
            self.render_size = Some(DOCKED_HD);
        }
    }

    fn save_config(&self, cfg: &Config) {
        if let Err(error) = cfg.save(&self.config_path) {
            eprintln!("controller.json: {error}");
        }
        if let Err(error) = switch::commit_saves() { eprintln!("{error}"); }
    }
}

/// What a frame draws (quads, text, frost), hashed: two frames with the same fingerprint look
/// the same on screen. Used only to notice a still picture for idle pacing.
pub fn frame_fingerprint(frame: &Frame) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    fn floats(h: &mut impl Hasher, values: &[f32]) {
        for v in values {
            v.to_bits().hash(h);
        }
    }
    frame.quads.len().hash(&mut h);
    for q in &frame.quads {
        q.texture.hash(&mut h);
        floats(&mut h, &q.rect[..]);
        floats(&mut h, &q.tint[..]);
        floats(&mut h, &q.bottom_tint[..]);
        floats(&mut h, &q.overlay_tint[..]);
        floats(&mut h, &q.uv[..]);
        floats(&mut h, &[q.rotation, q.shape]);
    }
    frame.text.len().hash(&mut h);
    for t in &frame.text {
        t.value.hash(&mut h);
        t.color.hash(&mut h);
        floats(&mut h, &t.rect[..]);
        floats(&mut h, &[t.size, t.presentation_scale]);
    }
    if let Some((a, b, amount)) = frame.frost {
        (a, b, amount.to_bits()).hash(&mut h);
    }
    (frame.overlay_start, frame.menu_underlay_end, frame.in_transition, frame.hd_art).hash(&mut h);
    h.finish()
}

impl App {
    /// Idle frame pacing: the story screen may redraw every ~33 ms instead of 16 ms while the
    /// picture has not changed for a while, nobody touches the controller, and nothing plays
    /// that needs a steady frame rate (films, the ending, auto-read, fast-forward, the remap
    /// overlay). Any changed frame or input goes straight back to 16 ms. Input is still polled
    /// every ~16 ms (winit's loop wakes at least that often). Off with the `fixed-60fps` file.
    pub(crate) fn switch_idle(&self) -> bool {
        let effects = &self.ui.director.state.effects;
        switch::idle_pacing()
            && self.ui.view == crate::ui::View::Play
            && self.switch.same_frames >= IDLE_AFTER_FRAMES
            && self.switch.last_input.elapsed() >= IDLE_AFTER_INPUT
            && self.switch.overlay.is_none()
            && !self.switch.paused
            && self.audio_setup.is_none()
            && !self.works.loading()
            && !self.ui.automatic
            && !self.ui.is_fast_forwarding()
            && effects.movie.is_none()
            && effects.movie_fade_to_white.is_none()
            && effects.true_credits.is_none()
    }

    /// A film (opening, memory film, TV ending) or auto-read is playing on the story screen.
    fn switch_media_playing(&self) -> bool {
        let effects = &self.ui.director.state.effects;
        !self.switch.paused
            && self.ui.view == crate::ui::View::Play
            && (self.ui.automatic || effects.movie.is_some() || effects.true_credits.is_some())
    }

    pub(crate) fn poll_pad(&mut self, events: &ActiveEventLoop) {
        self.system_events(events);
        switch::set_media_playback(self.switch_media_playing());
        // A navigation tap acts once its release flash has shown (src/ui/touch.rs).
        let signal = self.ui.take_touch_signal();
        self.signal(signal, events);
        let mut pad = self.switch.pad.take().unwrap_or_default();
        let mut mapper = match self.switch.mapper.take() {
            Some(mapper) => mapper,
            None => {
                let (cfg, notice) = Config::load(&self.switch.config_path);
                if let Some(notice) = notice.or(switch::startup_notice().map(str::to_owned)) {
                    self.ui.show_notice(notice);
                }
                Mapper::new(cfg)
            }
        };
        pad.set_single_joycon(mapper.cfg.preset == Preset::SingleJoycon);
        if self.ui.view == crate::ui::View::Settings
            && self.switch.guide_cfg.as_ref() != Some(&mapper.cfg)
        {
            // Rebuild the guide lines only when the config changes,
            // not every frame spent on the settings page.
            self.ui.switch_bindings = Overlay::new().lines(&mapper.cfg);
            self.ui.switch_masks = mapper.cfg.bindings;
            self.switch.guide_cfg = Some(mapper.cfg.clone());
        }
        // Left stick does nothing on the story screen (menus keep it);
        // the remap overlay still captures it wherever it was opened.
        mapper.nav_enabled =
            self.ui.view != crate::ui::View::Play || self.switch.overlay.is_some();
        // Right-stick Y scrolls / zooms where only a wheel would (timeline, book map, popups).
        mapper.stick_scroll = self.switch.overlay.is_none() && self.ui.wants_stick_scroll();
        let raw = pad.read();
        let now_ms = self.switch.epoch.elapsed().as_millis() as u64;
        // Physical ZL / ZR edges, tracked every frame (overlay, pause and
        // setup included) so a held trigger cannot fire stale on return.
        let triggers = raw.buttons & (Button::ZL.bit() | Button::ZR.bit());
        let trigger_edges = triggers & !self.switch.prev_triggers;
        self.switch.prev_triggers = triggers;
        let mut pad_events = if self.switch.paused {
            Vec::new()
        } else {
            mapper.update(&raw, now_ms)
        };
        let stick = |(x, y): (f32, f32)| x.abs() > 0.2 || y.abs() > 0.2;
        if raw.buttons != 0 || stick(raw.left) || stick(raw.right) || !pad_events.is_empty() {
            self.switch.last_input = Instant::now();
        }
        // On the Load page ZL / ZR toggle the normal / auto archive tab
        // (Tab). The action layer cannot tell ZR from R (both are
        // FastForward, which pages down), so this is physical, like the
        // settings L / R stepping below — and only while the triggers still
        // carry their reading actions (ZL rewind, ZR fast-forward); a trigger
        // remapped to a menu action keeps only that. The swallowed
        // FastForward also drops a same-frame R page-down.
        let archive_tab = self.switch.overlay.is_none()
            && !self.switch.paused
            && self.audio_setup.is_none()
            && trigger_edges != 0
            && self.ui.archive_tab_available()
            && ((trigger_edges & Button::ZL.bit() != 0
                && mapper.cfg.binding(PadAction::Rewind) & Button::ZL.bit() != 0)
                || (trigger_edges & Button::ZR.bit() != 0
                    && mapper.cfg.binding(PadAction::FastForward) & Button::ZR.bit() != 0));
        if archive_tab {
            pad_events.retain(|event| {
                !matches!(
                    event,
                    Event::Down(PadAction::Rewind | PadAction::FastForward)
                )
            });
            self.ui.archive_tab_toggle();
        }

        if self.audio_setup.is_some() {
            if pad_events.iter().any(|event| matches!(event, Event::Down(PadAction::Confirm | PadAction::Back | PadAction::Menu))) {
                events.exit();
            }
            self.switch.pad = Some(pad);
            self.switch.mapper = Some(mapper);
            return;
        }

        if pad_events.contains(&Event::Emergency) {
            self.switch.save_config(&mapper.cfg);
            self.ui.show_notice("按键已恢复默认（+ 与 - 同时按住 3 秒）");
        }
        if let Some(mut overlay) = self.switch.overlay.take() {
            // A guide request cannot be made under the overlay; drop any
            // stale one so closing does not immediately reopen it.
            self.ui.switch_remap_request = None;
            let mut cfg = mapper.cfg.clone();
            match overlay.handle(&mut cfg, mapper.pressed, now_ms) {
                OverlayResult::Stay => {
                    mapper.cfg = cfg;
                    self.switch.overlay = Some(overlay);
                }
                OverlayResult::Close => {
                    mapper.cfg = cfg;
                    self.switch.save_config(&mapper.cfg);
                    mapper.reset(raw.buttons);
                    self.ui.show_notice("按键设置已保存");
                }
            }
        } else {
            for event in pad_events {
                match event {
                    Event::Emergency => {}
                    Event::Down(PadAction::Remap) => {
                        // Leave fast-forward and open the overlay; it reads raw presses.
                        self.ui.gamepad(Event::Up(PadAction::FastForward));
                        mapper.reset(raw.buttons);
                        self.switch.overlay = Some(Overlay::new());
                        break;
                    }
                    event => {
                        let signal = self.ui.gamepad(event);
                        self.signal(signal, events);
                    }
                }
            }
            // The settings guide's remap chip / unbound row asks for the
            // overlay on a specific action. Reset the mapper so the press
            // that asked (confirm, or a touch) cannot stick or be captured.
            if let Some(request) = self.ui.switch_remap_request.take() {
                self.ui.gamepad(Event::Up(PadAction::FastForward));
                mapper.reset(raw.buttons);
                self.switch.overlay = Some(match request {
                    Some(action) => Overlay::at(action),
                    None => Overlay::new(),
                });
            }
            // The physical L / R shoulder buttons page through the settings
            // tabs, whatever they are bound to: their reading actions
            // (backlog, fast-forward) do nothing there. A shoulder remapped
            // to a menu action (confirm, back, directions) keeps only that.
            // Auto also steps the settings tabs itself (Y by default), so a
            // shoulder bound to Auto must not step a second time here.
            if !self.switch.paused {
                let menu = [
                    PadAction::Confirm,
                    PadAction::Back,
                    PadAction::Menu,
                    PadAction::Auto,
                    PadAction::Up,
                    PadAction::Down,
                    PadAction::Left,
                    PadAction::Right,
                ]
                .into_iter()
                .fold(0, |bits, action| bits | mapper.cfg.binding(action));
                let shoulders = mapper.pressed & !menu;
                if shoulders & Button::L.bit() != 0 {
                    self.ui.settings_tab_step(-1);
                }
                if shoulders & Button::R.bit() != 0 {
                    self.ui.settings_tab_step(1);
                }
            }
        }

        // A light pulse when a choice appears.
        let choices = self.ui.has_choices();
        if choices && !self.switch.choices_seen && mapper.cfg.rumble {
            pad.pulse(0.35, Duration::from_millis(90));
        }
        self.switch.choices_seen = choices;
        if self.switch.last_commit.elapsed() >= COMMIT_EVERY {
            self.switch.last_commit = Instant::now();
            if let Err(error) = switch::commit_saves() { self.ui.notify(error.to_string()); }
        }
        self.switch.pad = Some(pad);
        self.switch.mapper = Some(mapper);
    }

    /// Applet events. Also called straight from main.rs's `WindowEvent::Focused(false)`, which
    /// winit delivers in the same loop turn as the focus hook, so the focus-loss autosave runs
    /// before the loop sleeps (the system may suspend the game soon after HOME / sleep).
    pub(crate) fn system_events(&mut self, events: &ActiveEventLoop) {
        let sys = switch::take_events();
        if sys.focus_lost {
            // HOME menu or sleep: stop the audio feed, drop held buttons, keep the saves.
            self.switch.paused = true;
            switch::set_media_playback(false);
            self.ui.audio.pause_output(true);
            self.ui.audio.set_focused(false);
            self.ui.clear_held_inputs();
            self.ui.cancel_touch();
            if let Some(mapper) = &mut self.switch.mapper {
                mapper.reset(0);
            }
            // HOME/sleep may be followed by a force-close: autosave like exit does.
            if self.ui.view != crate::ui::View::Title {
                self.ui.autosave();
            }
            if let Err(error) = switch::commit_saves() { self.ui.notify(error.to_string()); }
        }
        if sys.focus_gained || sys.resumed {
            self.switch.paused = false;
            self.ui.audio.pause_output(false);
            self.ui.audio.set_focused(true);
            if let (Some(mapper), Some(pad)) = (&mut self.switch.mapper, &mut self.switch.pad) {
                let held = pad.read().buttons;
                mapper.reset(held);
            }
            self.next_frame = Instant::now();
            // Do not feed the whole suspended span to the演出 clock on resume.
            self.ui.reset_frame_clock();
        }
        if sys.mode_changed {
            let docked = switch::docked();
            let wants_hd = self.switch.config().docked_1080p && docked;
            if wants_hd != self.switch.render_size.is_some() {
                self.ui.show_notice("分辨率将在下次启动时切换");
            }
        }
        // HOME -> Close Software (exit locked in main.rs): appletMainLoop returns false in the
        // same turn, so winit sends CloseRequested (autosave) and leaves the loop; main.rs then
        // commits and closes the saves and ends the process. This branch only covers an
        // ExitRequest seen here first.
        if sys.exit_requested {
            if self.ui.view != crate::ui::View::Title {
                self.ui.autosave();
            }
            if let Err(error) = switch::commit_saves() { self.ui.notify(error.to_string()); }
            events.exit();
        }
    }

    /// The remap overlay, above everything else.
    pub(crate) fn draw_switch_overlay(&self, frame: &mut Frame) {
        // Touch press/release feedback sits above the UI but below the remap overlay.
        self.ui.draw_touch_feedback(frame);
        let (Some(overlay), Some(mapper)) = (&self.switch.overlay, &self.switch.mapper) else {
            return;
        };
        use crate::render::{H, W};
        frame.begin_overlay();
        frame.rect([0., 0., W, H], [0.03, 0.05, 0.08, 0.82]);
        let (x, width) = (W * 0.5 - 380., 760.);
        frame.text(
            "switch_remap_title",
            "按键设置",
            [x, 28., width, 40.],
            28.,
            [240, 244, 248, 255],
        );
        let lines = overlay.lines(&mapper.cfg);
        let row_h = 30.;
        let top = 82.;
        for (i, (label, value, selected)) in lines.iter().enumerate() {
            let y = top + i as f32 * row_h;
            if *selected {
                frame.rect([x - 12., y - 2., width + 24., row_h], [0.55, 0.75, 0.9, 0.28]);
            }
            let color = if *selected { [255, 255, 255, 255] } else { [200, 210, 220, 255] };
            frame.text(format!("switch_remap_l{i}"), label.clone(), [x, y, 360., row_h], 19., color);
            frame.text(
                format!("switch_remap_v{i}"),
                value.clone(),
                [x + 380., y, width - 380., row_h],
                19.,
                color,
            );
        }
        frame.text(
            "switch_remap_hint",
            overlay.message.clone(),
            [x, H - 52., width, 36.],
            18.,
            [230, 236, 242, 255],
        );
    }
}
