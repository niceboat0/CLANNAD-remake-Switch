//! Touch feedback for the shared button path (Switch touchscreen).
//!
//! Every tappable `Button` gets the same response, drawn once over the finished frame:
//! touch-down darkens the control and sends a soft ripple out from the finger, a release
//! that activates flashes it, and a press that drifts more than `CANCEL_DISTANCE` is
//! cancelled (it fades out and activates nothing). Navigation taps wait `DEFER` so the
//! flash is seen before the screen changes. After every lift the pointer leaves the
//! canvas, so no hover highlight stays stuck where the finger was.
//!
//! Desktop mouse behaviour is unchanged: everything here is gated on `ENABLED`.
use super::motion::ease_in_out;
use super::{Action, Button, Rect, Signal, Ui, View, contains};
use crate::render::{Frame, H, W};
use std::time::{Duration, Instant};

/// Touch handling only applies to the Switch build; desktop mouse input keeps its behaviour.
pub(super) const ENABLED: bool = cfg!(target_os = "horizon");
/// A press that drifts further than this from where it went down activates nothing.
pub(super) const CANCEL_DISTANCE: f32 = 20.;
/// Smallest comfortable finger target, in canvas pixels.
pub(super) const MIN_TARGET: f32 = 48.;
/// How long a navigation tap waits so its release flash is visible before the action.
/// Long enough that a button which changes page is seen pressed, short of feeling late.
const DEFER: Duration = Duration::from_millis(140);
const PRESS_MS: f32 = 110.;
const RIPPLE_MS: f32 = 280.;
const RELEASE_MS: f32 = 170.;
const CANCEL_MS: f32 = 120.;
/// Pressed controls shrink to this scale where a surface can draw it (story choices).
const PRESSED_SCALE: f32 = 0.96;

#[derive(Clone)]
struct Press {
    key: String,
    rect: Rect,
    origin: (f32, f32),
    view: View,
    at: Instant,
    /// Backdrops (tap outside to close) take the tap without any visible feedback.
    quiet: bool,
    cancelled: bool,
}

struct Released {
    press: Press,
    at: Instant,
    activated: bool,
}

struct Deferred {
    action: Action,
    view: View,
    cursor: usize,
    due: Instant,
}

#[derive(Default)]
pub(super) struct TouchState {
    held: Option<Press>,
    released: Option<Released>,
    deferred: Option<Deferred>,
}

fn key(action: &Action) -> String {
    format!("{action:?}")
}

/// Full-height, full-width or very large targets are backdrops, not buttons.
fn quiet(rect: Rect) -> bool {
    rect[3] >= H - 20. || rect[2] >= W - 20. || rect[2] * rect[3] >= W * H * 0.3
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn elapsed_ms(at: Instant) -> f32 {
    at.elapsed().as_secs_f32() * 1000.
}

/// Grows `rect` around its centre so both sides reach at least `MIN_TARGET` on the Switch,
/// without growing past `max_pad` on any side (keeps neighbouring targets apart).
pub(super) fn touch_target(rect: Rect, max_pad: f32) -> Rect {
    if !ENABLED {
        return rect;
    }
    let pad_x = ((MIN_TARGET - rect[2]) * 0.5).clamp(0., max_pad);
    let pad_y = ((MIN_TARGET - rect[3]) * 0.5).clamp(0., max_pad);
    [
        rect[0] - pad_x,
        rect[1] - pad_y,
        rect[2] + pad_x * 2.,
        rect[3] + pad_y * 2.,
    ]
}

/// Scale quads and text drawn since `start` about `center`. A scale of 1 leaves them.
pub(super) fn shrink_drawn(f: &mut Frame, start: (usize, usize), center: [f32; 2], scale: f32) {
    if (scale - 1.).abs() < 0.001 {
        return;
    }
    for quad in &mut f.quads[start.0..] {
        let [x, y, w, h] = quad.rect;
        quad.rect = [
            center[0] + (x - center[0]) * scale,
            center[1] + (y - center[1]) * scale,
            w * scale,
            h * scale,
        ];
        quad.pivot = [
            center[0] + (quad.pivot[0] - center[0]) * scale,
            center[1] + (quad.pivot[1] - center[1]) * scale,
        ];
    }
    for text in &mut f.text[start.1..] {
        text.rect[0] = center[0] + (text.rect[0] - center[0]) * scale;
        text.rect[1] = center[1] + (text.rect[1] - center[1]) * scale;
        text.presentation_scale *= scale;
    }
}

/// `rect` scaled about its centre.
pub(super) fn scaled(rect: Rect, scale: f32) -> Rect {
    let [x, y, w, h] = rect;
    [
        x + w * (1. - scale) * 0.5,
        y + h * (1. - scale) * 0.5,
        w * scale,
        h * scale,
    ]
}

/// Navigation and story taps whose release flash should be seen before the screen changes.
fn defers(view: View, action: &Action) -> bool {
    matches!(
        view,
        View::Play | View::Pause | View::TitleConfirm | View::QuitConfirm | View::Extras
    ) && matches!(
        action,
        Action::Choice(_)
            | Action::Open(_)
            | Action::Back
            | Action::Start(_)
            | Action::StartAfterStory
            | Action::Continue
            | Action::Quit
            | Action::ConfirmReset
            | Action::CancelReset
    )
}

impl Ui {
    /// A tap that arrives while the previous one is still waiting to act is swallowed, so a
    /// quick double tap cannot act twice (or act on the screen the first tap opened).
    pub(super) fn touch_swallows_press(&self) -> bool {
        ENABLED && self.inputs.touch.deferred.is_some()
    }

    /// Touch-down: remember the control under the finger for the pressed state.
    pub(super) fn touch_down(&mut self) {
        if !ENABLED {
            return;
        }
        let cursor = self.cursor;
        let press = self
            .menu
            .pointer_ready()
            .then(|| {
                self.buttons
                    .iter()
                    .rev()
                    .find(|b| contains(b.rect, cursor))
                    .map(|b: &Button| Press {
                        key: key(&b.action),
                        rect: b.rect,
                        origin: cursor,
                        view: self.view,
                        at: Instant::now(),
                        quiet: quiet(b.rect),
                        cancelled: false,
                    })
            })
            .flatten();
        self.inputs.touch.held = press;
        if self.inputs.touch.held.is_some() {
            self.inputs.touch.released = None;
        }
    }

    /// The finger moved: a drag beyond `CANCEL_DISTANCE` cancels the press for good.
    pub(super) fn touch_moved(&mut self, pointer: (f32, f32)) {
        if !ENABLED || pointer == (-1., -1.) {
            return;
        }
        if let Some(press) = &mut self.inputs.touch.held
            && distance(press.origin, pointer) > CANCEL_DISTANCE
        {
            press.cancelled = true;
        }
    }

    /// The Switch's release hit test. The control that was pressed wins over a neighbour the
    /// finger slid onto; a press dragged beyond `CANCEL_DISTANCE` activates nothing.
    pub(super) fn touch_release_hit(
        &self,
        press: Option<((f32, f32), Option<Action>)>,
    ) -> Option<Action> {
        let under = || {
            self.buttons
                .iter()
                .rev()
                .find(|b| contains(b.rect, self.cursor))
                .map(|b| b.action.clone())
        };
        let Some((origin, pressed)) = press else {
            return under();
        };
        let cancelled = self.inputs.touch.held.as_ref().is_some_and(|p| p.cancelled)
            || distance(origin, self.cursor) > CANCEL_DISTANCE;
        if cancelled {
            return None;
        }
        pressed.or_else(under)
    }

    /// Lift: start the release (or cancel) animation. Returns the action to perform now;
    /// a navigation tap is instead held for `DEFER` and performed by `take_touch_signal`.
    pub(super) fn touch_release(&mut self, action: Option<Action>) -> Option<Action> {
        if !ENABLED {
            return action;
        }
        let Some(mut press) = self.inputs.touch.held.take() else {
            return action;
        };
        if distance(press.origin, self.cursor) > CANCEL_DISTANCE {
            press.cancelled = true;
        }
        let activated = !press.cancelled
            && press.view == self.view
            && action.as_ref().is_some_and(|a| key(a) == press.key);
        let deferred = activated
            && !self.settings.no_window_animation
            && !press.quiet
            && action.as_ref().is_some_and(|a| defers(self.view, a));
        let quiet = press.quiet;
        self.inputs.touch.released = (!quiet).then(|| Released {
            press,
            at: Instant::now(),
            activated,
        });
        if deferred {
            let (view, cursor) = (self.view, self.director.cursor());
            self.inputs.touch.deferred = action.map(|action| Deferred {
                action,
                view,
                cursor,
                due: Instant::now() + DEFER,
            });
            return None;
        }
        action
    }

    /// After a lift the finger is gone: drop the pointer so no hover state stays stuck.
    pub(super) fn touch_lifted(&mut self) {
        if ENABLED {
            self.pointer_moved((-1., -1.));
        }
    }

    /// Performs a deferred tap once its release flash has shown. Called every frame by the
    /// Switch input loop; the tap is dropped if the screen changed underneath it.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub fn take_touch_signal(&mut self) -> Signal {
        let due = self
            .inputs
            .touch
            .deferred
            .as_ref()
            .is_some_and(|d| Instant::now() >= d.due);
        if !due {
            return Signal::None;
        }
        let deferred = self.inputs.touch.deferred.take().unwrap();
        if deferred.view != self.view || deferred.cursor != self.director.cursor() {
            return Signal::None;
        }
        self.perform(deferred.action)
    }

    /// Drops any held or pending tap (focus lost, HOME menu).
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub fn cancel_touch(&mut self) {
        self.inputs.touch = Default::default();
    }

    /// How pressed `action`'s control looks, 0..=1: rises while held, stays lit through the
    /// release flash and a deferred tap. Lets a surface match its controller-focus emphasis.
    pub(super) fn touch_emphasis(&self, action: &Action) -> f32 {
        if !ENABLED {
            return 0.;
        }
        let wanted = key(action);
        let touch = &self.inputs.touch;
        if let Some(press) = &touch.held
            && press.key == wanted
            && press.view == self.view
            && !press.cancelled
        {
            return super::motion::progress(
                elapsed_ms(press.at),
                PRESS_MS,
                !self.settings.no_window_animation,
            );
        }
        if touch
            .deferred
            .as_ref()
            .is_some_and(|d| key(&d.action) == wanted)
        {
            return 1.;
        }
        if let Some(released) = &touch.released
            && released.activated
            && released.press.key == wanted
            && released.press.view == self.view
        {
            return 1.
                - super::motion::progress(
                    elapsed_ms(released.at),
                    RELEASE_MS,
                    !self.settings.no_window_animation,
                );
        }
        0.
    }

    fn press_amount(&self, action: &Action) -> f32 {
        if !ENABLED || self.settings.no_window_animation {
            return 0.;
        }
        let wanted = key(action);
        let touch = &self.inputs.touch;
        if let Some(press) = touch
            .held
            .as_ref()
            .filter(|p| p.key == wanted && !p.cancelled)
        {
            ease_in_out(elapsed_ms(press.at) / PRESS_MS)
        } else if let Some(released) = touch.released.as_ref().filter(|r| r.press.key == wanted) {
            1. - ease_in_out(elapsed_ms(released.at) / RELEASE_MS)
        } else if touch
            .deferred
            .as_ref()
            .is_some_and(|d| key(&d.action) == wanted)
        {
            1.
        } else {
            0.
        }
    }

    /// Scale for a story choice: shrinks to `PRESSED_SCALE` while held and springs back.
    pub(super) fn touch_scale(&self, action: &Action) -> f32 {
        1. - (1. - PRESSED_SCALE) * self.press_amount(action)
    }

    /// A lighter shrink for other controls. Wider controls shrink less, so the pause
    /// menu's full-width row only tightens a little.
    pub(super) fn touch_press_scale(&self, action: &Action, width: f32) -> f32 {
        let shrink = (0.04 * (96. / width.max(64.))).clamp(0.012, 0.04);
        1. - shrink * self.press_amount(action)
    }

    /// Where the pressed control is drawn this frame (menus slide, lists scroll).
    fn touch_rect(&self, press: &Press) -> Option<Rect> {
        if press.view != self.view {
            return None;
        }
        Some(
            self.buttons
                .iter()
                .rev()
                .find(|b| key(&b.action) == press.key)
                .map_or(press.rect, |b| b.rect),
        )
    }

    /// The shared press/release feedback, drawn once over the finished frame.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub fn draw_touch_feedback(&self, f: &mut Frame) {
        if !ENABLED || self.settings.no_window_animation {
            return;
        }
        let touch = &self.inputs.touch;
        if let Some(press) = touch.held.as_ref().filter(|p| !p.quiet)
            && let Some(rect) = self.touch_rect(press)
        {
            let ms = elapsed_ms(press.at);
            if press.cancelled {
                // The drag cancelled it: let the pressed state melt away.
                let fade = 1. - ease_in_out(ms.min(CANCEL_MS) / CANCEL_MS);
                paint(f, rect, press.origin.0, fade, 1., 0.);
            } else {
                paint(
                    f,
                    rect,
                    press.origin.0,
                    ease_in_out(ms / PRESS_MS),
                    ms / RIPPLE_MS,
                    0.,
                );
            }
        }
        if let Some(released) = &touch.released
            && let Some(rect) = self.touch_rect(&released.press)
        {
            let ms = elapsed_ms(released.at);
            let ripple = elapsed_ms(released.press.at) / RIPPLE_MS;
            if released.activated {
                // Release: the veil lifts while a short flash confirms the tap.
                let t = (ms / RELEASE_MS).min(1.);
                if t < 1. || touch.deferred.is_some() {
                    let hold = if touch.deferred.is_some() { 1. } else { 1. - t };
                    paint(
                        f,
                        rect,
                        released.press.origin.0,
                        hold * 0.6,
                        ripple,
                        1. - ease_in_out(t),
                    );
                }
            } else if ms < CANCEL_MS {
                let fade = 1. - ease_in_out(ms / CANCEL_MS);
                paint(f, rect, released.press.origin.0, fade, ripple, 0.);
            }
        }
    }
}

/// Veil (`press` 0..=1), ripple from the finger (`ripple` progress) and release `flash`.
fn paint(f: &mut Frame, rect: Rect, origin_x: f32, press: f32, ripple: f32, flash: f32) {
    let [x, y, w, h] = rect;
    if w <= 1. || h <= 1. {
        return;
    }
    if press > 0.001 {
        f.rect(rect, [0.10, 0.20, 0.27, 0.13 * press]);
        // The same accent rule the hover state uses, so touch and controller agree.
        f.rect([x, y + h - 2., w, 2.], [0.48, 0.65, 0.78, 0.85 * press]);
    }
    let ripple = ripple.clamp(0., 1.);
    if press > 0.001 && ripple < 1. {
        let spread = ease_in_out(ripple);
        let alpha = 0.32 * (1. - ripple) * press;
        let centre = origin_x.clamp(x, x + w);
        let reach = (w.max(h) * spread).max(8.);
        let left = (centre - reach).max(x);
        let right = (centre + reach).min(x + w);
        if centre - left > 0.5 {
            f.horizontal_gradient(
                [left, y, centre - left, h],
                [1., 1., 1., 0.],
                [1., 1., 1., alpha],
            );
        }
        if right - centre > 0.5 {
            f.horizontal_gradient(
                [centre, y, right - centre, h],
                [1., 1., 1., alpha],
                [1., 1., 1., 0.],
            );
        }
    }
    if flash > 0.001 {
        f.rect(rect, [1., 1., 1., 0.26 * flash]);
    }
}
