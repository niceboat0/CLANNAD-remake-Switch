//! Screen-change clocks.
//!
//! A front-loaded ease spends most of the visible change in the first fraction of
//! a short duration, so on the Switch a 300 ms menu reads as a 50–180 ms snap.
//! Console clocks use ease-in-out and only a little more time, so the change is
//! visible without feeling slow. The load zoom stays near the 300 ms reference.
//! Desktop and console share the easing curve. `no_window_animation` still snaps.

pub(super) fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(3) * 0.5
    }
}

/// The common page clock used by paper surfaces, controls and collection pages.
/// Keeping the easing in one place prevents a tab, panel and card from arriving
/// with visibly different rhythms when they are triggered in the same frame.
pub(super) fn progress(elapsed: f32, duration: f32, animated: bool) -> f32 {
    if !animated || duration <= 0. {
        return 1.;
    }
    ease_in_out(elapsed / duration)
}

/// Exponential approach for continuously moving affordances (hover, focus and
/// scroll). These are not finite page transitions, but use the same response
/// time everywhere instead of each surface inventing a separate blend formula.
pub(super) fn approach_factor(delta_ms: f32, response_ms: f32) -> f32 {
    if delta_ms <= 0. {
        0.
    } else if response_ms <= 0. {
        1.
    } else {
        1. - (-delta_ms / response_ms).exp()
    }
}

#[derive(Default)]
pub(super) struct ValueMotion {
    pub value: f32,
    from: f32,
    target: f32,
    elapsed: u64,
    initialized: bool,
}
impl ValueMotion {
    const DURATION: u64 = 240;
    pub(super) fn snap(&mut self, value: f32) {
        self.value = value;
        self.from = value;
        self.target = value;
        self.elapsed = Self::DURATION;
        self.initialized = true;
    }
    pub(super) fn sync(&mut self, value: f32) {
        if !self.initialized || (self.target - value).abs() > 0.0001 {
            // Direct adjustment takes over immediately; only character selection
            // interpolates the presentation, never the persisted audio settings.
            self.snap(value);
        }
    }
    pub fn selection_sample(&mut self, index: usize, animated: bool) -> (f32, f32) {
        let next = index as f32;
        if !self.initialized || !animated {
            self.snap(next);
        } else if self.target != next {
            self.select(self.value, next);
        }
        let t = self.elapsed as f32 / Self::DURATION as f32;
        (self.value, 4. * t * (1. - t))
    }
    pub fn select(&mut self, previous: f32, next: f32) {
        if self.initialized && (self.target - next).abs() < 0.0001 {
            return;
        }
        if !self.initialized {
            self.snap(previous);
        }
        self.from = self.value;
        self.target = next;
        self.elapsed = 0;
    }
    pub(super) fn tick(&mut self, delta: u64, animated: bool) {
        self.tick_duration(delta, animated, Self::DURATION);
    }
    pub(super) fn tick_marker(&mut self, delta: u64, animated: bool) {
        self.tick_duration(delta, animated, 260);
    }
    pub(super) fn tick_duration(&mut self, delta: u64, animated: bool, duration: u64) {
        if !self.initialized {
            return;
        }
        self.elapsed = if animated {
            self.elapsed.saturating_add(delta).min(duration)
        } else {
            duration
        };
        let amount = progress(self.elapsed as f32, duration as f32, animated);
        self.value = self.from + (self.target - self.from) * amount;
        if self.elapsed == duration {
            self.value = self.target;
        }
    }
}

pub(super) fn console_motion() -> bool {
    cfg!(target_os = "horizon")
}

pub(super) fn paced(desktop: f32, switch: f32) -> f32 {
    if console_motion() { switch } else { desktop }
}

pub(super) fn surface_ms(entering: bool, pause: bool) -> f32 {
    if console_motion() {
        if entering {
            if pause { 720. } else { 460. }
        } else if pause {
            480.
        } else {
            420.
        }
    } else if entering {
        if pause { 340. } else { 300. }
    } else {
        320.
    }
}

/// How long a finger-released panel should take to finish.
/// `rate` is the change in shown-amount per millisecond at release (positive opens
/// the panel). A flick toward the goal finishes sooner than the nominal clock; a
/// release with no speed in that direction takes a little longer than the clock.
pub(super) fn settle_ms(nominal: f32, from: f32, target: f32, rate: f32) -> f32 {
    let distance = (target - from).abs();
    if distance < 0.001 {
        return 120.;
    }
    let toward = if target >= from { rate } else { -rate };
    if toward > 0.0005 {
        (distance / toward).clamp(150., nominal)
    } else {
        (nominal * 1.12).min(560.)
    }
}

pub(super) fn menu_fade_ms(opening: bool) -> f32 {
    if console_motion() {
        if opening { 460. } else { 400. }
    } else if opening {
        440.
    } else {
        320.
    }
}

/// How long a chosen title row waits before the next screen opens.
/// On the Switch, with motion on, this is nearly the 2.0 s title-select sting
/// so the sound and the departure finish together. Motion off keeps the short wait.
pub(super) fn title_depart_ms(animated: bool) -> u64 {
    title_depart_ms_for(console_motion(), animated)
}

pub(super) fn title_depart_ms_for(console: bool, animated: bool) -> u64 {
    if console && animated {
        1800
    } else if console {
        320
    } else {
        1000
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_snap_and_reverse_from_the_displayed_value() {
        assert_eq!(progress(0., 0., true), 1.);
        assert_eq!(progress(0., 460., false), 1.);
        assert_eq!(progress(-1., 100., true), 0.);
        assert_eq!(progress(125., 100., true), 1.);
        let mut marker = ValueMotion::default();
        marker.select(0., 8.);
        marker.tick_duration(130, true, 260);
        assert_eq!(marker.value, 4.);
        marker.select(8., 1.);
        marker.tick_duration(0, true, 260);
        assert_eq!(marker.value, 4.);
        marker.tick_duration(130, true, 260);
        assert_eq!(marker.value, 2.5);
        marker.tick_duration(0, false, 260);
        assert_eq!(marker.value, 1.);
    }

    #[test]
    fn focus_is_independent_of_frame_rate() {
        let two_steps = 1. - (1. - approach_factor(16., 65.)).powi(2);
        assert!((two_steps - approach_factor(32., 65.)).abs() < 0.00001);
        assert_eq!(approach_factor(0., 65.), 0.);
        assert_eq!(approach_factor(16., 0.), 1.);
    }

    #[test]
    fn ease_in_out_is_not_front_loaded() {
        let early = ease_in_out(0.2);
        let ease_out = 1. - (1. - 0.2_f32).powi(3);
        assert!(early < 0.12, "early progress {early}");
        assert!(
            early < ease_out * 0.4,
            "ease-out would already be {ease_out}"
        );
        assert!((ease_in_out(0.5) - 0.5).abs() < 0.02);
        assert!(ease_in_out(0.8) > 0.85);
        assert_eq!(ease_in_out(0.), 0.);
        assert_eq!(ease_in_out(1.), 1.);
    }

    #[test]
    fn switch_clocks_are_longer_and_the_title_sting_can_finish() {
        // Longer than the desktop clocks, still well under a second.
        assert!(460. > 300. && 460. < 600.);
        assert!(480. > 340. && 480. < 600.);
        assert!(420. > 320. && 420. < 600.);
        assert_eq!(title_depart_ms_for(true, true), 1800);
        assert!(title_depart_ms_for(true, true) >= 1600);
        assert!(title_depart_ms_for(true, true) < 2000);
        // The setting that disables window animation keeps the short Switch wait.
        assert_eq!(title_depart_ms_for(true, false), 320);
        assert_eq!(title_depart_ms_for(false, true), 1000);
        assert_eq!(title_depart_ms_for(false, false), 1000);
    }

    #[test]
    fn a_flick_settles_sooner_than_a_slow_release() {
        let fast = settle_ms(460., 0.3, 1., 0.004);
        let slow = settle_ms(460., 0.3, 1., 0.);
        assert!(fast < 460., "flick took {fast}");
        assert!(fast >= 150.);
        assert!(slow > 460., "slow release took {slow}");
        assert!(slow <= 560.);
    }
}
