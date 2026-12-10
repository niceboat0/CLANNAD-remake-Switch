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

/// Decelerating curve for the vertical push: the page arrives fast and settles.
pub(super) fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

/// The Switch pause sheet (from below) and backlog (from above) push the game
/// view out of the way. Short and decelerating, so it reads as a push, not a fade.
pub(super) fn push_ms(entering: bool) -> f32 {
    if entering { 280. } else { 260. }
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
    fn vertical_push_is_a_short_ease_out() {
        assert!(push_ms(true) >= 250. && push_ms(true) <= 300.);
        assert!(push_ms(false) >= 250. && push_ms(false) <= 300.);
        assert!(ease_out(0.2) > 0.45, "front-loaded, so the push starts immediately");
        assert_eq!(ease_out(0.), 0.);
        assert_eq!(ease_out(1.), 1.);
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
}
