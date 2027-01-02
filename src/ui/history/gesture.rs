//! Touch gestures (Switch). The patched winit reports the touch screen as the mouse, so a finger
//! is a left press, cursor moves and a left release. Ported back from the pre-2.2.2
//! `history/gesture.rs` (fb714bc1), reduced to the discrete gestures: the finger-following
//! panel previews of the old version relied on menu surface hooks the current UI no longer has.
//!
//! - Play: a quick downward swipe opens the backlog, a quick upward swipe opens the pause menu;
//!   neither advances the text. A sideways swipe, a slow stroke, and a press that started on a
//!   control and drifted past the touch-cancel distance are not taps either, so the lift does
//!   not advance the line. A short tap on empty space still does.
//! - Backlog: a drag scrolls the list with the finger and keeps gliding after release; a drag is
//!   never also a tap. An upward flick that starts below the list closes the backlog instead.
//! - Pause closes with a downward flick. The backlog, settings, the archive and the collection
//!   pages close with a rightward flick.
//!
//! Desktop mice keep their behaviour: everything is gated on `Touch::enabled`, which is only on
//! in the Switch build.
use super::super::touch::CANCEL_DISTANCE;
use super::*;
use std::time::Instant;

/// How far a swipe must travel, in canvas pixels.
const SWIPE_DISTANCE: f32 = 80.;
/// A swipe is a flick: slower strokes are ignored (but still do not advance the text).
const SWIPE_MS: u128 = 650;
/// The main axis must be this many times longer than the other one.
const AXIS_RATIO: f32 = 1.8;
/// Movement after which a backlog press becomes a drag (and stops being a tap).
const DRAG_SLOP: f32 = 14.;
/// In Play, a stroke longer than this that is not a swipe is swallowed instead of advancing.
/// A press that started on a control is swallowed earlier, once it passes
/// `touch::CANCEL_DISTANCE`. Empty space keeps this larger slop, so a short drift still
/// advances.
const SWIPE_SLOP: f32 = 32.;
/// Glide: velocity decays with this time constant; a glide faster than `GLIDE_CATCH` is
/// "caught" by the next touch instead of that touch pressing whatever is under it.
const GLIDE_DECAY_MS: f32 = 325.;
const GLIDE_MAX: f32 = 6.;
const GLIDE_STOP: f32 = 0.02;
const GLIDE_CATCH: f32 = 0.25;
/// A finger that rested this long before lifting does not fling.
const FLING_IDLE_MS: u128 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Swipe {
    Down,
    Up,
    Left,
    Right,
}

/// The swipe a finger stroke of `(dx, dy)` canvas pixels over `ms` milliseconds makes, if any.
pub(in crate::ui) fn classify(dx: f32, dy: f32, ms: u128) -> Option<Swipe> {
    if ms > SWIPE_MS {
        None
    } else if dy >= SWIPE_DISTANCE && dy >= AXIS_RATIO * dx.abs() {
        Some(Swipe::Down)
    } else if -dy >= SWIPE_DISTANCE && -dy >= AXIS_RATIO * dx.abs() {
        Some(Swipe::Up)
    } else if -dx >= SWIPE_DISTANCE && -dx >= AXIS_RATIO * dy.abs() {
        Some(Swipe::Left)
    } else if dx >= SWIPE_DISTANCE && dx >= AXIS_RATIO * dy.abs() {
        Some(Swipe::Right)
    } else {
        None
    }
}

struct Press {
    start: (f32, f32),
    at: Instant,
    view: View,
    /// The backlog's scroll position when this press started a possible drag.
    scroll: Option<f32>,
    /// The finger's y when the drag began following it.
    anchor: f32,
    dragged: bool,
    /// This press stopped a glide; its release presses nothing.
    caught: bool,
    last: (f32, Instant),
    /// Scroll velocity in canvas pixels per millisecond (positive towards later lines).
    velocity: f32,
    /// The finger went down on a button or other control.
    on_control: bool,
    /// It has since drifted past the touch-cancel distance. Sticky, matching `touch_moved`.
    cancelled_control: bool,
    /// Started below the backlog list, so an upward flick closes instead of scrolling.
    from_bottom: bool,
}

pub(in crate::ui) struct Touch {
    pub(in crate::ui) enabled: bool,
    press: Option<Press>,
    velocity: f32,
}

impl Default for Touch {
    fn default() -> Self {
        Self {
            enabled: cfg!(target_os = "horizon"),
            press: None,
            velocity: 0.,
        }
    }
}

impl Touch {
    /// A new backlog keeps the setting but no press or glide from an earlier one.
    pub(super) fn fresh(&self) -> Self {
        Self {
            enabled: self.enabled,
            ..Self::default()
        }
    }
    /// Focus lost or the HOME menu: forget the finger and stop any glide.
    pub(in crate::ui) fn cancel(&mut self) {
        self.press = None;
        self.velocity = 0.;
    }
}

impl History {
    /// Continue a fling. Called every frame from `tick_navigation`.
    pub(super) fn tick_glide(&mut self, delta: u64) {
        if self.touch.press.is_some() || self.touch.velocity == 0. {
            return;
        }
        if self.languages_open {
            self.touch.velocity = 0.;
            return;
        }
        let dt = delta.min(50) as f32;
        let max = self.max_scroll();
        let next = self.scroll_y + self.touch.velocity * dt;
        if next <= 0. || next >= max {
            self.scroll_y = next.clamp(0., max);
            self.touch.velocity = 0.;
            return;
        }
        self.scroll_y = next;
        self.touch.velocity *= (-dt / GLIDE_DECAY_MS).exp();
        if self.touch.velocity.abs() < GLIDE_STOP {
            self.touch.velocity = 0.;
        }
    }
    #[cfg(test)]
    pub(in crate::ui) fn gliding(&self) -> bool {
        self.touch.velocity != 0.
    }
}

impl Ui {
    /// Left press (a finger landing on the Switch).
    pub(in crate::ui) fn gesture_pressed(&mut self) {
        if !self.history.touch.enabled {
            return;
        }
        if !matches!(
            self.view,
            View::Play
                | View::History
                | View::Pause
                | View::Settings
                | View::Fonts
                | View::Save
                | View::Load
                | View::Extras
                | View::MusicRoom
                | View::Achievements
                | View::Credits
        ) {
            self.history.touch.press = None;
            return;
        }
        let backlog = self.view == View::History
            && self.menu.pointer_ready()
            && !self.history.languages_open
            && !self.history.rewinding();
        let now = Instant::now();
        let origin = self.cursor;
        let from_bottom = self.view == View::History && self.history_below_list(origin);
        let on_control = self.buttons.iter().any(|button| contains(button.rect, origin));
        let view = self.view;
        let scroll = self.history.scroll_y;
        let touch = &mut self.history.touch;
        let caught = backlog && touch.velocity.abs() > GLIDE_CATCH;
        touch.velocity = 0.;
        touch.press = Some(Press {
            start: origin,
            at: now,
            view,
            scroll: backlog.then_some(scroll),
            anchor: origin.1,
            dragged: false,
            caught,
            last: (origin.1, now),
            velocity: 0.,
            on_control,
            cancelled_control: false,
            from_bottom,
        });
    }

    /// Cursor move (the finger sliding). Scrolls the backlog once the press became a drag.
    pub(in crate::ui) fn gesture_moved(&mut self, pointer: (f32, f32)) {
        if pointer == (-1., -1.) {
            return;
        }
        let backlog = self.view == View::History && !self.history.languages_open;
        let max = self.history.max_scroll();
        let Some(p) = self.history.touch.press.as_mut() else {
            return;
        };
        let (dx, dy) = (pointer.0 - p.start.0, pointer.1 - p.start.1);
        let travelled = dx * dx + dy * dy;
        // Cancel sticks for the rest of the press, even if the finger later returns.
        if p.on_control && travelled > CANCEL_DISTANCE * CANCEL_DISTANCE {
            p.cancelled_control = true;
        }
        if !p.dragged && travelled > DRAG_SLOP * DRAG_SLOP {
            p.dragged = true;
            p.anchor = pointer.1;
            p.last = (pointer.1, Instant::now());
        }
        // A flick that started under the list closes the page; it must not move the list.
        let Some(from) = p.scroll.filter(|_| p.dragged && backlog && !p.from_bottom) else {
            return;
        };
        let now = Instant::now();
        let ms = now.duration_since(p.last.1).as_secs_f32() * 1000.;
        if ms > 0.5 {
            let sample = -(pointer.1 - p.last.0) / ms;
            // Old samples matter less; a long pause resets the estimate.
            let keep = if ms > 100. { 0. } else { (-ms / 40.).exp() };
            p.velocity = sample * (1. - keep) + p.velocity * keep;
            p.last = (pointer.1, now);
        }
        let scroll = (from - (pointer.1 - p.anchor)).clamp(0., max);
        self.history.scroll_y = scroll;
    }

    /// Drops the press without acting: another drag surface (a slider, the archive or music
    /// room scrubber, the gallery compare) took this stroke.
    pub(in crate::ui) fn gesture_discard(&mut self) {
        self.history.touch.press = None;
    }

    /// Left release. `Some(None)` swallows the release (a drag, a caught glide, a slow stroke
    /// in Play, or a press that started on a control and was cancelled by drift);
    /// `Some(Some(action))` replaces it with the swipe's action; `None` lets the usual
    /// tap/click handling run.
    pub(in crate::ui) fn gesture_released(&mut self) -> Option<Option<Action>> {
        let p = self.history.touch.press.take()?;
        if p.view != self.view || self.cursor == (-1., -1.) {
            return None;
        }
        let (dx, dy) = (self.cursor.0 - p.start.0, self.cursor.1 - p.start.1);
        let travelled = dx * dx + dy * dy;
        let swipe = classify(dx, dy, p.at.elapsed().as_millis());
        let cancelled =
            p.cancelled_control || (p.on_control && travelled > CANCEL_DISTANCE * CANCEL_DISTANCE);
        if self.view == View::History {
            // Up from the bottom band closes. Anywhere in the list, the same motion scrolls.
            if p.from_bottom
                && matches!(swipe, Some(Swipe::Up))
                && self.menu.pointer_ready()
                && !self.history.rewinding()
            {
                return Some(Some(Action::Back));
            }
            if let Some(action) = self.dismiss_swipe(swipe) {
                return Some(Some(action));
            }
            if p.scroll.is_some() && p.dragged && !p.from_bottom {
                let fresh = p.last.1.elapsed().as_millis() <= FLING_IDLE_MS;
                let velocity = if fresh && !self.history.languages_open {
                    p.velocity.clamp(-GLIDE_MAX, GLIDE_MAX)
                } else {
                    0.
                };
                self.history.touch.velocity =
                    if velocity.abs() < GLIDE_STOP { 0. } else { velocity };
                return Some(None);
            }
            if p.dragged || p.caught || cancelled {
                return Some(None);
            }
            return None;
        }
        if let Some(action) = self.dismiss_swipe(swipe) {
            return Some(Some(action));
        }
        if self.view != View::Play || !self.menu.pointer_ready() || self.inputs.edit.is_some() {
            return None;
        }
        match swipe {
            Some(Swipe::Down) => Some(Some(Action::Open(View::History))),
            // Up opens the pause sheet from the bottom. Rollback stays on its button
            // and on the controller.
            Some(Swipe::Up) => Some(Some(Action::Open(View::Pause))),
            Some(Swipe::Right) | Some(Swipe::Left) => Some(None),
            // The button already will not fire. Swallow the lift so Play does not
            // treat it as the default left click (advance, or finish the typewriter).
            None if cancelled => Some(None),
            // A stroke that travelled is not a tap, so it must not advance the text either.
            None if travelled > SWIPE_SLOP * SWIPE_SLOP => Some(None),
            None => None,
        }
    }

    /// True when the point is under the backlog list, in the page's own coordinates.
    fn history_below_list(&self, screen: (f32, f32)) -> bool {
        let local = self.menu.local_point(false, screen);
        local.1 >= super::LIST[1] + super::LIST[3]
    }

    /// Swipe-to-dismiss for pages whose close is otherwise a corner button or B.
    /// Play is not here: down opens history and up opens pause.
    fn dismiss_swipe(&self, swipe: Option<Swipe>) -> Option<Action> {
        if !self.menu.pointer_ready() || self.inputs.edit.is_some() || self.panel.overlay_open() {
            return None;
        }
        let back = Some(Action::Back);
        match (self.view, swipe) {
            // Pause rises from the bottom, so a downward flick closes it.
            (View::Pause, Some(Swipe::Down)) => back,
            (View::History, Some(Swipe::Right))
                if !self.history.rewinding() && !self.history.languages_open =>
            {
                back
            }
            (View::Settings | View::Fonts, Some(Swipe::Right))
                if self.font_dropdown.is_none() && self.panel.dragging.is_none() =>
            {
                back
            }
            (
                View::Save
                | View::Load
                | View::Extras
                | View::MusicRoom
                | View::Achievements
                | View::Credits,
                Some(Swipe::Right),
            ) => back,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_needs_a_quick_mostly_straight_stroke() {
        assert_eq!(classify(0., 120., 200), Some(Swipe::Down));
        assert_eq!(classify(10., -120., 200), Some(Swipe::Up));
        assert_eq!(classify(120., 10., 200), Some(Swipe::Right));
        assert_eq!(classify(-120., 0., 200), Some(Swipe::Left));
        // Too slow, too short, or diagonal: not a swipe.
        assert_eq!(classify(0., 120., 900), None);
        assert_eq!(classify(0., 40., 100), None);
        assert_eq!(classify(100., 100., 100), None);
    }

    fn stroke(ui: &mut Ui, from: (f32, f32), to: (f32, f32)) -> Option<Option<Action>> {
        ui.cursor = from;
        ui.gesture_pressed();
        let steps = 6;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            ui.gesture_moved(p);
            ui.cursor = p;
        }
        ui.gesture_released()
    }

    #[test]
    fn play_swipes_open_pages_and_drags_never_advance() {
        let (mut ui, path) = crate::ui::tests::temporary_ui("gesture-play");
        ui.perform(Action::Jump("hill.question".into()));
        ui.director.tick(500);
        ui.history.touch.enabled = true;
        ui.buttons.clear();
        assert!(matches!(
            stroke(&mut ui, (640., 200.), (640., 400.)),
            Some(Some(Action::Open(View::History)))
        ));
        assert!(matches!(
            stroke(&mut ui, (640., 500.), (640., 300.)),
            Some(Some(Action::Open(View::Pause)))
        ));
        // A sideways flick and a slow wander are swallowed, not taps.
        assert!(matches!(stroke(&mut ui, (400., 300.), (600., 300.)), Some(None)));
        ui.cursor = (400., 300.);
        ui.gesture_pressed();
        ui.gesture_moved((460., 340.));
        ui.cursor = (460., 340.);
        assert!(matches!(ui.gesture_released(), Some(None)));
        // A still tap still falls through to the usual handling (advance).
        assert!(stroke(&mut ui, (400., 300.), (404., 302.)).is_none());
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn disabled_touch_leaves_the_mouse_alone() {
        let (mut ui, path) = crate::ui::tests::temporary_ui("gesture-off");
        ui.perform(Action::Jump("hill.question".into()));
        ui.history.touch.enabled = false;
        assert!(stroke(&mut ui, (640., 200.), (640., 400.)).is_none());
        std::fs::remove_dir_all(path).ok();
    }

    #[test]
    fn backlog_glide_decays_and_stops_at_the_ends() {
        let mut history = History { height: 5000., scroll_y: 1000., ..Default::default() };
        history.touch.velocity = 2.;
        history.tick_glide(16);
        assert!(history.scroll_y > 1000.);
        assert!(history.gliding());
        for _ in 0..400 {
            history.tick_glide(16);
        }
        assert!(!history.gliding());
        history.touch.velocity = -GLIDE_MAX;
        for _ in 0..400 {
            history.tick_glide(16);
        }
        assert!(history.scroll_y >= 0.);
        assert!(!history.gliding());
    }
}
