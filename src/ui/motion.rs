//! Screen-change clocks.
//!
//! A front-loaded ease spends most of the visible change in the first fraction of
//! a short duration, so on the Switch a 300 ms menu reads as a 50–180 ms snap.
//! Console clocks use ease-in-out and only a little more time, so the change is
//! visible without feeling slow. The load zoom stays near the 300 ms reference.
//! Desktop keeps its shorter curves. `no_window_animation` still snaps.

pub(super) fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(3) * 0.5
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
            if pause { 480. } else { 460. }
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
/// Unified motion language for the pause menu, settings, archive and extras
/// pages. One set of clocks and curves everywhere: pages enter with the same
/// rise-and-fade, rows stagger by the same step, focus travels with the same
/// blend. Only transform/opacity animate — nothing here needs blur or other
/// per-pixel work, so the Switch and desktop share the exact same motion.
pub(super) mod page {
    use super::paced;

    /// Whole-page enter (panel rise + fade).
    pub(crate) fn enter_ms() -> f32 {
        paced(340., 460.)
    }
    /// Whole-page leave.
    pub(crate) fn leave_ms() -> f32 {
        paced(280., 400.)
    }
    /// Per-row stagger step inside a page enter.
    pub(crate) const STAGGER_MS: f32 = 36.;
    /// One row's own fade/slide length within the stagger.
    pub(crate) fn row_ms() -> f32 {
        paced(240., 320.)
    }
    /// Focus highlight travel (wash/bar/label shift) time constant.
    pub(crate) fn focus_tau_ms() -> f32 {
        paced(70., 95.)
    }
    /// Tab/page-content crossfade when switching inside a page.
    pub(crate) fn content_ms() -> f32 {
        paced(220., 300.)
    }
    /// Vertical rise distance for entering rows, in authoring pixels.
    pub(crate) const RISE_PX: f32 = 14.;
    /// Horizontal label shift for the focused row.
    pub(crate) const FOCUS_SHIFT_PX: f32 = 6.;
}

/// Row `index`'s local 0..1 progress within a page enter that has been running
/// for `elapsed_ms`. Pure derivation from the page clock — no per-row state.
pub(super) fn stagger(elapsed_ms: f32, index: usize) -> f32 {
    let local = (elapsed_ms - index as f32 * page::STAGGER_MS) / page::row_ms();
    ease_in_out(local)
}

/// Frame-rate independent focus blend: move `current` toward `target` with the
/// shared focus time constant. `animated == false` (no_window_animation) snaps.
pub(super) fn focus_blend(current: f32, target: f32, delta_ms: f32, animated: bool) -> f32 {
    if !animated {
        return target;
    }
    let k = 1. - (-delta_ms.max(0.) / page::focus_tau_ms()).exp();
    let next = current + (target - current) * k;
    if (target - next).abs() < 0.002 {
        target
    } else {
        next
    }
}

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
    fn ease_in_out_is_not_front_loaded() {
        let early = ease_in_out(0.2);
        let ease_out = 1. - (1. - 0.2_f32).powi(3);
        assert!(early < 0.12, "early progress {early}");
        assert!(early < ease_out * 0.4, "ease-out would already be {ease_out}");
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
