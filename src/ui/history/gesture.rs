//! Touch gestures (Switch). The patched winit reports the touch screen as the mouse, so a finger
//! is a left press, cursor moves and a left release. In Play a quick downward swipe opens the
//! backlog and a quick upward swipe opens the pause menu from the bottom; neither advances the
//! text. A sideways swipe does not open pause, and it does not advance the line either. While
//! the finger is down the panel follows it; on release it finishes if the drag passed the commit
//! threshold or was a flick, otherwise it springs back. A press that started on a control and
//! drifted past the touch-cancel distance is not a tap, so the lift does not advance the line.
//! A short tap on empty space still does. In the backlog a drag scrolls the list with the finger
//! and keeps gliding after release; a drag is never also a tap. An upward flick that starts
//! below the list (the bottom band) closes the backlog and does not scroll it. Settings, the
//! archive and the collection pages close by a rightward drag that pushes the page with the
//! finger. Desktop mice keep the old behaviour (`Touch::enabled` is off there).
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
/// Glide: velocity halves roughly every 225 ms, and a glide faster than this is "caught" by the
/// next touch instead of that touch pressing whatever is under it.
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

/// Which edge the panel grows from while a finger is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum FollowEdge {
    /// History, sliding down from the top. Shown amount is a fraction of the screen height.
    Top,
    /// Pause, rising from the bottom. Shown amount is a fraction of the screen height.
    Bottom,
    /// Settings, archive and collection pages. Shown 1 is on screen; 0 is off to the right.
    Right,
}

/// Translation that puts a full-screen panel at `shown` (0 hidden, 1 resting).
pub(super) fn follow_delta(edge: FollowEdge, shown: f32) -> (f32, f32) {
    match edge {
        FollowEdge::Top => (0., (shown - 1.) * 720.),
        FollowEdge::Bottom if cfg!(target_os = "horizon") => ((1280. - crate::ui::paper::EXTRAS_EDGE) * (1. - shown), 0.),
        FollowEdge::Bottom => (0., (1. - shown) * 720.),
        FollowEdge::Right => ((1. - shown) * 1280., 0.),
    }
}

/// How far the page underneath moves so the incoming sheet pushes it off.
/// History comes from the top and drives the reading screen downward; the menu
/// comes from the bottom and drives it upward. Horizontal pages keep their own push.
pub(in crate::ui) fn scene_push_dy(edge: FollowEdge, shown: f32) -> f32 {
    match edge {
        FollowEdge::Top => shown * 720.,
        FollowEdge::Bottom if cfg!(target_os = "horizon") => 0.,
        FollowEdge::Bottom => -shown * 720.,
        FollowEdge::Right => 0.,
    }
}

fn shift_prefix(f: &mut Frame, end: (usize, usize), dx: f32, dy: f32) {
    if dx == 0. && dy == 0. {
        return;
    }
    for quad in &mut f.quads[..end.0] {
        quad.rect[0] += dx;
        quad.rect[1] += dy;
        quad.pivot[0] += dx;
        quad.pivot[1] += dy;
    }
    for text in &mut f.text[..end.1] {
        text.rect[0] += dx;
        text.rect[1] += dy;
        if let Some(clip) = text.clip.as_mut() {
            clip[0] += dx;
            clip[1] += dy;
        }
    }
}

fn translate_range(f: &mut Frame, start: (usize, usize), dx: f32, dy: f32) {
    if dx == 0. && dy == 0. {
        return;
    }
    for quad in &mut f.quads[start.0..] {
        quad.rect[0] += dx;
        quad.rect[1] += dy;
        quad.pivot[0] += dx;
        quad.pivot[1] += dy;
    }
    for text in &mut f.text[start.1..] {
        text.rect[0] += dx;
        text.rect[1] += dy;
        if let Some(clip) = text.clip.as_mut() {
            clip[0] += dx;
            clip[1] += dy;
        }
    }
}

/// The panel position tracks the finger. `settle` eases it home after release.
#[derive(Debug, Clone, Copy)]
pub(super) struct Follow {
    pub edge: FollowEdge,
    /// 0 = hidden past the edge, 1 = fully on screen.
    pub shown: f32,
    pub opening: bool,
    pub settle: Option<f32>,
    /// Change in `shown` per millisecond. Positive reveals more of the panel.
    pub rate: f32,
}

/// A drag this far (as a fraction of the axis) finishes instead of springing back.
const FOLLOW_COMMIT: f32 = 0.22;
/// How far a list drag may pull past the first or last line before the rubber stops it.
const OVERSCROLL: f32 = 72.;

fn rubber_scroll(raw: f32, max: f32) -> f32 {
    if raw < 0. {
        -OVERSCROLL * (1. - (raw / OVERSCROLL).exp())
    } else if raw > max {
        let over = raw - max;
        max + OVERSCROLL * (1. - (-over / OVERSCROLL).exp())
    } else {
        raw
    }
}

/// One step of the panel spring. `rate` is shown-amount per millisecond.
pub(super) fn spring_panel(shown: f32, rate: f32, goal: f32, dt: f32) -> (f32, f32) {
    let dt = dt.min(32.);
    let stiffness = 0.00048;
    let damp = 0.016;
    let rate = rate + (stiffness * (goal - shown) - damp * rate) * dt;
    let shown = (shown + rate * dt).clamp(0., 1.);
    (shown, rate)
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

/// A settings list the finger can drag. Stored at press time so a later move scrolls it
/// instead of tapping a row or dismissing the page.
#[derive(Clone, Copy)]
enum ListKind {
    Font,
    Music,
    Gallery,
    Achievement,
}
enum ListGrab {
    Voices { origin: f32 },
    Rows { kind: ListKind, origin: i32, row: f32 },
}
enum ListScroll {
    Voice(f32),
    Rows(ListKind, i32),
}

struct Press {
    start: (f32, f32),
    at: Instant,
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
    /// Last panel `shown` sample, for the release-velocity estimate.
    panel_shown: f32,
    panel_at: Instant,
    panel_rate: f32,
    /// The finger went down on a button or other control.
    on_control: bool,
    /// It has since drifted past the touch-cancel distance. Sticky, matching `touch_moved`.
    cancelled_control: bool,
    /// Started below the backlog list, so an upward flick closes instead of scrolling.
    from_bottom: bool,
    list: Option<ListGrab>,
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
}

impl History {
    /// Continue a fling. Called every frame from `tick_navigation`.
    pub(super) fn tick_glide(&mut self, delta: u64) {
        if self.touch.press.is_some() {
            return;
        }
        if self.languages_open {
            self.touch.velocity = 0.;
            return;
        }
        let dt = delta.min(50) as f32;
        let max = self.max_scroll();
        let outside = self.scroll_y < -0.4 || self.scroll_y > max + 0.4;
        if !outside && self.touch.velocity == 0. {
            return;
        }
        if outside {
            let target = self.scroll_y.clamp(0., max);
            let pull = 1. - (-dt / 70.).exp();
            self.scroll_y += (target - self.scroll_y) * pull;
            self.touch.velocity *= (-dt / 50.).exp();
            if (self.scroll_y - target).abs() < 0.4 {
                self.scroll_y = target;
                self.touch.velocity = 0.;
            }
            return;
        }
        if self.touch.velocity == 0. {
            return;
        }
        let next = self.scroll_y + self.touch.velocity * dt;
        if next < 0. || next > max {
            // A short, damped pull past the end. The branch above springs back.
            let over = if next < 0. {
                next
            } else {
                next - max
            };
            let limited = over.clamp(-OVERSCROLL, OVERSCROLL);
            self.scroll_y = if next < 0. { limited } else { max + limited };
            self.touch.velocity *= 0.25;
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
        let backlog = self.view == View::History
            && self.menu.pointer_ready()
            && !self.history.languages_open
            && !self.history.rewinding();
        let now = Instant::now();
        let origin = self.cursor;
        let local = self.menu.local_point(false, origin);
        let from_bottom = self.view == View::History && self.history_below_list(origin);
        let list = self
            .settings_list_grab(local)
            .or_else(|| self.catalog_grab(origin));
        let on_control = self
            .buttons
            .iter()
            .any(|button| contains(button.rect, origin));
        if self.history.follow.is_some_and(|follow| follow.settle.is_some()) {
            self.history.follow = None;
        }
        let touch = &mut self.history.touch;
        let caught = backlog && touch.velocity.abs() > GLIDE_CATCH;
        touch.velocity = 0.;
        touch.press = Some(Press {
            start: origin,
            at: now,
            scroll: backlog.then_some(self.history.scroll_y),
            anchor: origin.1,
            dragged: false,
            caught,
            last: (origin.1, now),
            velocity: 0.,
            panel_shown: 0.,
            panel_at: now,
            panel_rate: 0.,
            on_control,
            cancelled_control: false,
            from_bottom,
            list,
        });
    }

    /// Cursor move (the finger sliding). Scrolls the backlog once the press became a drag.
    pub(in crate::ui) fn gesture_moved(&mut self, pointer: (f32, f32)) {
        if pointer == (-1., -1.) {
            return;
        }
        let backlog = self.view == View::History && !self.history.languages_open;
        let max = self.history.max_scroll();
        let (grabbed, tracking) = {
            let Some(p) = self.history.touch.press.as_mut() else {
                return;
            };
            let (dx, dy) = (pointer.0 - p.start.0, pointer.1 - p.start.1);
            // Cancel sticks for the rest of the press, even if the finger later returns.
            if p.on_control && dx * dx + dy * dy > CANCEL_DISTANCE * CANCEL_DISTANCE {
                p.cancelled_control = true;
            }
            if !p.dragged && dx * dx + dy * dy > DRAG_SLOP * DRAG_SLOP {
                p.dragged = true;
                p.anchor = pointer.1;
                p.last = (pointer.1, Instant::now());
            }
            let tracking = (p.dragged && p.list.is_none()).then_some((dx, dy, p.from_bottom));
            let grabbed = if p.dragged {
                match p.list {
                    Some(ListGrab::Voices { origin }) => {
                        Some(ListScroll::Voice(origin - (pointer.1 - p.start.1)))
                    }
                    Some(ListGrab::Rows { kind, origin, row }) => {
                        let rows = ((pointer.1 - p.start.1) / row.max(1.)).round() as i32;
                        Some(ListScroll::Rows(kind, origin - rows))
                    }
                    None => None,
                }
            } else {
                None
            };
            (grabbed, tracking)
        };
        if let Some((dx, dy, from_bottom)) = tracking {
            self.track_panel(dx, dy, from_bottom);
            self.sync_follow_motion();
        }
        match grabbed {
            Some(ListScroll::Voice(scroll)) => {
                self.settings_design.drag_voices(scroll);
                return;
            }
            Some(ListScroll::Rows(ListKind::Font, row)) => {
                self.drag_font_dropdown(row);
                return;
            }
            Some(ListScroll::Rows(ListKind::Music, row)) => {
                self.set_music_offset(row);
                return;
            }
            Some(ListScroll::Rows(ListKind::Gallery, row)) => {
                self.set_gallery_offset(row);
                return;
            }
            Some(ListScroll::Rows(ListKind::Achievement, row)) => {
                self.set_achievement_top(row);
                return;
            }
            None => {}
        }
        let Some(p) = self.history.touch.press.as_mut() else {
            return;
        };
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
        let raw = from - (pointer.1 - p.anchor);
        self.history.scroll_y = rubber_scroll(raw, max);
    }

    /// Left release. `Some(None)` swallows the release (a drag, a caught glide, a slow stroke
    /// in Play, or a press that started on a control and was cancelled by drift);
    /// `Some(Some(action))` replaces it with the swipe's action; `None` lets the usual
    /// tap/click handling run.
    pub(in crate::ui) fn gesture_released(&mut self) -> Option<Option<Action>> {
        let p = self.history.touch.press.take()?;
        let (dx, dy) = (self.cursor.0 - p.start.0, self.cursor.1 - p.start.1);
        let travelled = dx * dx + dy * dy;
        let swipe = classify(dx, dy, p.at.elapsed().as_millis());
        if let Some(action) = self.finish_panel_follow(swipe) {
            return Some(action);
        }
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
            if p.scroll.is_some() && p.dragged && !p.from_bottom {
                let fresh = p.last.1.elapsed().as_millis() <= FLING_IDLE_MS;
                self.history.touch.velocity = if fresh && !self.history.languages_open {
                    p.velocity.clamp(-GLIDE_MAX, GLIDE_MAX)
                } else {
                    0.
                };
                if self.history.touch.velocity.abs() < GLIDE_STOP {
                    self.history.touch.velocity = 0.;
                }
                return Some(None);
            }
            if p.from_bottom && (p.dragged || p.caught) {
                return Some(None);
            }
            return p.caught.then_some(None);
        }
        // A vertical drag in a list scrolls it. The page's dismiss swipe still wins:
        // music and achievements close to the right, the gallery closes downward.
        let vertical = dy.abs() >= dx.abs();
        let dismisses = matches!(
            (self.view, swipe),
            (View::CgGallery, Some(Swipe::Down))
                | (View::MusicRoom | View::Achievements, Some(Swipe::Right))
        );
        if p.list.is_some() && p.dragged && vertical && !dismisses {
            return Some(None);
        }
        if self.view == View::CgGallery
            && !self.cg_gallery.holds_pointer()
            && !self.cg_gallery_full()
        {
            match swipe {
                Some(Swipe::Left) => {
                    self.gallery_step(-1);
                    return Some(None);
                }
                Some(Swipe::Right) => {
                    self.gallery_step(1);
                    return Some(None);
                }
                _ => {}
            }
        }
        if let Some(action) = self.dismiss_swipe(swipe, p.start) {
            return Some(Some(action));
        }
        if self.view != View::Play || !self.menu.pointer_ready() || self.inputs.edit.is_some() {
            return None;
        }
        match swipe {
            Some(Swipe::Down) => Some(Some(Action::Open(View::History))),
            // Up opens the pause sheet from the bottom. Rollback stays on its button
            // and on the controller; the reading-screen up-swipe is the menu now.
            Some(Swipe::Up) => Some(Some(Action::Open(View::Pause))),
            Some(Swipe::Right) | Some(Swipe::Left) => Some(None),
            None
                if !p.on_control
                    && !cancelled
                    && travelled <= SWIPE_SLOP * SWIPE_SLOP
                    && p.at.elapsed().as_millis() >= LONG_PRESS_MS =>
            {
                Some(Some(Action::ToggleDialogue))
            }
            // The button already will not fire. Swallow the lift so Play does not
            // treat it as the default left click (advance, or finish the typewriter).
            // A real swipe above still wins. Empty space keeps SWIPE_SLOP.
            None if cancelled => Some(None),
            // A stroke that travelled is not a tap, so it must not advance the text either.
            None if travelled > SWIPE_SLOP * SWIPE_SLOP => Some(None),
            None => None,
        }
    }

    fn track_panel(&mut self, dx: f32, dy: f32, from_bottom: bool) {
        if !self.history.touch.enabled || self.inputs.edit.is_some() {
            return;
        }
        let previous = self.history.follow;
        let follow = if self.view == View::Play && self.menu.pointer_ready() {
            if dy > 18. && dy >= dx.abs() * 1.2 {
                Some(Follow {
                    edge: FollowEdge::Top,
                    shown: (dy / 720.).clamp(0., 1.),
                    opening: true,
                    settle: None,
                    rate: 0.,
                })
            } else if -dy > 18. && -dy >= dx.abs() * 1.2 {
                Some(Follow {
                    edge: FollowEdge::Bottom,
                    shown: (-dy / 720.).clamp(0., 1.),
                    opening: true,
                    settle: None,
                    rate: 0.,
                })
            } else {
                None
            }
        } else if self.view == View::History && from_bottom && !self.history.rewinding() {
            let up = -dy;
            if up > 8. && up >= dx.abs() {
                Some(Follow {
                    edge: FollowEdge::Top,
                    shown: (1. - up / 720.).clamp(0., 1.),
                    opening: false,
                    settle: None,
                    rate: 0.,
                })
            } else {
                None
            }
        } else if self.view == View::Pause && self.menu.pointer_ready() {
            if dy > 18. && dy >= dx.abs() * 1.2 {
                Some(Follow {
                    edge: FollowEdge::Bottom,
                    shown: (1. - dy / 720.).clamp(0., 1.),
                    opening: false,
                    settle: None,
                    rate: 0.,
                })
            } else {
                None
            }
        } else if self.right_push_page(from_bottom) && dx > 18. && dx >= dy.abs() * 1.2 {
            Some(Follow {
                edge: FollowEdge::Right,
                shown: (1. - dx / 1280.).clamp(0., 1.),
                opening: false,
                settle: None,
                rate: 0.,
            })
        } else {
            None
        };
        let follow = follow.map(|mut follow| {
            if let Some(prev) = previous.filter(|prev| {
                prev.edge == follow.edge && prev.opening == follow.opening && prev.settle.is_none()
            }) {
                if let Some(press) = self.history.touch.press.as_mut() {
                    let now = Instant::now();
                    let ms = now.duration_since(press.panel_at).as_secs_f32() * 1000.;
                    if ms > 0.5 {
                        let sample = (follow.shown - press.panel_shown) / ms;
                        let keep = if ms > 80. { 0. } else { (-ms / 36.).exp() };
                        follow.rate = sample * (1. - keep) + press.panel_rate * keep;
                        press.panel_shown = follow.shown;
                        press.panel_at = now;
                        press.panel_rate = follow.rate;
                    } else {
                        follow.rate = prev.rate;
                    }
                }
            }
            follow
        });
        self.history.follow = follow;
    }

    /// Pages whose close gesture is a rightward push. The gallery keeps horizontal
    /// flicks for changing pictures, so it is not here.
    fn right_push_page(&self, _from_bottom: bool) -> bool {
        if !self.menu.pointer_ready() || self.inputs.edit.is_some() || self.page_is_leaving() {
            return false;
        }
        if self.archive_zooming() {
            return false;
        }
        if self.view == View::MusicRoom && self.music_gesture_claimed(self.cursor) {
            return false;
        }
        matches!(
            self.view,
            View::Settings
                | View::Fonts
                | View::Save
                | View::Load
                | View::Extras
                | View::MusicRoom
                | View::Achievements
                | View::Credits
        )
    }

    /// While a close-drag is down, the page's own motion clock holds the finger position
    /// so the painted surface and the later settle start from the same place.
    fn sync_follow_motion(&mut self) {
        let Some(follow) = self.history.follow else {
            return;
        };
        if follow.opening || follow.settle.is_some() {
            return;
        }
        let shown = follow.shown;
        let pause = follow.edge == FollowEdge::Bottom;
        self.menu.hold_surface(pause, shown);
        if follow.edge == FollowEdge::Right {
            self.hold_page(shown);
        }
    }

    /// Commit the panel if the finger went far enough (or it was a flick). Otherwise spring back.
    /// `Some` replaces the release. `None` lets the older swipe handling run.
    fn finish_panel_follow(&mut self, swipe: Option<Swipe>) -> Option<Option<Action>> {
        let follow = self.history.follow?;
        if follow.settle.is_some() {
            return None;
        }
        let flick = match (follow.edge, follow.opening) {
            (FollowEdge::Top, true) => matches!(swipe, Some(Swipe::Down)),
            (FollowEdge::Bottom, true) => matches!(swipe, Some(Swipe::Up)),
            (FollowEdge::Top, false) => matches!(swipe, Some(Swipe::Up)),
            (FollowEdge::Bottom, false) => matches!(swipe, Some(Swipe::Down)),
            (FollowEdge::Right, false) => matches!(swipe, Some(Swipe::Right)),
            (FollowEdge::Right, true) => false,
        };
        let commit = if follow.opening {
            flick || follow.shown >= FOLLOW_COMMIT
        } else {
            flick || follow.shown <= 1. - FOLLOW_COMMIT
        };
        if commit {
            if follow.opening {
                // The open animation continues from the finger instead of restarting at the edge.
                self.menu.seed_amount = Some(follow.shown);
                self.menu.seed_rate = follow.rate;
            } else {
                let pause = follow.edge == FollowEdge::Bottom;
                self.menu.release_surface(pause, 0., follow.rate);
                if follow.edge == FollowEdge::Right {
                    self.hold_page(follow.shown);
                }
            }
            self.history.follow = None;
            let action = match (follow.edge, follow.opening) {
                (FollowEdge::Top, true) => Action::Open(View::History),
                (FollowEdge::Bottom, true) => Action::Open(View::Pause),
                _ => Action::Back,
            };
            Some(Some(action))
        } else {
            let pause = follow.edge == FollowEdge::Bottom;
            let goal = if follow.opening { 0. } else { 1. };
            if follow.opening {
                // The preview is the follow itself; springing clears it.
                self.history.follow = Some(Follow {
                    settle: Some(goal),
                    ..follow
                });
            } else {
                self.menu.release_surface(pause, goal, follow.rate);
                if follow.edge == FollowEdge::Right {
                    self.release_page(goal, follow.rate);
                }
                self.history.follow = None;
            }
            // The lift is not a tap. The panel eases back to where it started.
            Some(None)
        }
    }

    pub(in crate::ui) fn tick_panel_follow(&mut self, delta: u64) {
        let Some(follow) = self.history.follow.as_mut() else {
            return;
        };
        let Some(goal) = follow.settle else {
            return;
        };
        let mut left = delta as f32;
        let mut shown = follow.shown;
        let mut rate = follow.rate;
        while left > 0. {
            let step = left.min(16.);
            (shown, rate) = spring_panel(shown, rate, goal, step);
            left -= step;
        }
        follow.shown = shown;
        follow.rate = rate;
        if (follow.shown - goal).abs() < 0.015 && follow.rate.abs() < 0.00035 {
            self.history.follow = None;
        }
    }

    /// Draw the panel where the finger currently holds it, over the sharp scene.
    pub(in crate::ui) fn paint_panel_follow(&mut self, f: &mut Frame) {
        let Some(follow) = self.history.follow else {
            return;
        };
        if follow.shown < 0.012 || !follow.opening || self.view != View::Play {
            return;
        }
        if follow.edge == FollowEdge::Top {
            self.prepare_history_for_follow();
        }
        f.begin_overlay();
        let start = (f.quads.len(), f.text.len());
        let kept = self.buttons.len();
        match follow.edge {
            FollowEdge::Top => self.draw_history(f),
            FollowEdge::Bottom => self.pause_menu(f),
            FollowEdge::Right => {}
        }
        self.buttons.truncate(kept);
        let (dx, dy) = follow_delta(follow.edge, follow.shown);
        // The reading screen leaves as the sheet comes in, including while the finger
        // is still down. Settings and the archive keep the horizontal push instead.
        if cfg!(target_os = "horizon") {
            shift_prefix(f, start, 0., scene_push_dy(follow.edge, follow.shown));
        }
        translate_range(f, start, dx, dy);
        // The window clips whatever sits past the edge. A second scissor through the
        // panel is what split the history cover from its text.
        f.overlay_clip = Some([0., 0., 1280., 720.]);
    }

    pub(in crate::ui) fn panel_is_closing(&self) -> bool {
        self.history.follow.is_some_and(|follow| !follow.opening)
    }

    /// Close-drags write the finger into the surface clock (`sync_follow_motion`), and that
    /// clock is what paints the panel. A second translation here used to clip the history
    /// on a horizontal seam, so the cover and the text no longer moved as one piece.
    pub(in crate::ui) fn shift_closing_follow(&self, _f: &mut Frame) {}

    fn prepare_history_for_follow(&mut self) {
        if !self.history.rows.is_empty() {
            return;
        }
        let touch = std::mem::take(&mut self.history.touch);
        let follow = self.history.follow.take();
        self.open_history();
        self.history.touch = touch;
        self.history.follow = follow;
    }

    /// True when the point is under the backlog list, in the page's own coordinates.
    fn history_below_list(&self, screen: (f32, f32)) -> bool {
        let local = self.menu.local_point(false, screen);
        local.1 >= super::LIST[1] + super::LIST[3]
    }

    fn settings_list_grab(&self, local: (f32, f32)) -> Option<ListGrab> {
        if !self.history.touch.enabled
            || self.view != View::Settings
            || self.panel.reset.is_some()
            || self.inputs.edit.is_some()
        {
            return None;
        }
        if self.font_dropdown.is_some() && self.font_list_contains(local) {
            return Some(ListGrab::Rows {
                kind: ListKind::Font,
                origin: self.font_dropdown_offset as i32,
                row: 31.,
            });
        }
        if self.settings_tab == 3 && contains(VOICE_LIST, local) {
            return Some(ListGrab::Voices {
                origin: self.settings_design.voice_scroll_value(),
            });
        }
        None
    }

    fn catalog_grab(&self, screen: (f32, f32)) -> Option<ListGrab> {
        if !self.history.touch.enabled {
            return None;
        }
        match self.view {
            View::MusicRoom if self.music_list_contains(screen) => Some(ListGrab::Rows {
                kind: ListKind::Music,
                origin: self.music_scroll() as i32,
                row: 46.,
            }),
            View::CgGallery if !self.cg_gallery_full() && self.gallery_list_contains(screen) => {
                Some(ListGrab::Rows {
                    kind: ListKind::Gallery,
                    origin: self.gallery_scroll() as i32,
                    row: 72.,
                })
            }
            View::Achievements if self.achievement_list_contains(screen) => Some(ListGrab::Rows {
                kind: ListKind::Achievement,
                origin: self.achievement_scroll() as i32,
                row: 64.,
            }),
            _ => None,
        }
    }

    /// Swipe-to-dismiss for pages whose close used to be only a corner button.
    /// Play is not here: down opens history and up opens pause.
    fn dismiss_swipe(&self, swipe: Option<Swipe>, origin: (f32, f32)) -> Option<Action> {
        if !self.menu.pointer_ready() || self.inputs.edit.is_some() || self.page_is_leaving() {
            return None;
        }
        let back = Some(Action::Back);
        match (self.view, swipe) {
            // Pause rises from the bottom, so a downward flick closes it.
            (View::Pause, Some(Swipe::Down)) => back,
            (View::Save | View::Load, Some(Swipe::Right)) if !self.archive_zooming() => back,
            (View::Settings | View::Fonts, Some(Swipe::Right))
                if !self.settings_slider_at(origin) && self.settings_list_grab(self.menu.local_point(false, origin)).is_none() =>
            {
                back
            }
            (View::Extras, Some(Swipe::Right)) => back,
            (View::MusicRoom, Some(Swipe::Right)) if !self.music_gesture_claimed(origin) => back,
            (View::Achievements, Some(Swipe::Right)) => back,
            (View::Credits, Some(Swipe::Right)) => back,
            // Horizontal flicks stay free for stepping pictures.
            (View::CgGallery, Some(Swipe::Down)) if !self.cg_gallery.holds_pointer() => {
                back
            }
            _ => None,
        }
    }

    fn settings_slider_at(&self, screen: (f32, f32)) -> bool {
        self.panel.dragging.is_some()
            || self
                .panel
                .sliders
                .iter()
                .any(|slider| contains(slider.rect, screen))
    }
}

/// Character names on the voice tab. Local page coordinates, matching the drawn grid.
const VOICE_LIST: Rect = [489., 281., 656., 146.];

/// In Play, a stroke longer than this that is not a swipe is swallowed instead of advancing.
/// A press that started on a control is swallowed earlier, once it passes
/// `touch::CANCEL_DISTANCE`: that press is already cancelled, and the lift must not fall
/// through to Advance. Empty space keeps this larger slop, so a short drift there still
/// advances. The two distances are intentionally not the same.
const SWIPE_SLOP: f32 = 32.;
/// A still press this long on empty reading space hides or shows the dialogue.
const LONG_PRESS_MS: u128 = 550;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_push_moves_the_old_page_the_other_way() {
        // Fully open: the new page rests at 0 and the old page is one screen away.
        assert_eq!(follow_delta(FollowEdge::Top, 1.), (0., 0.));
        assert_eq!(scene_push_dy(FollowEdge::Top, 1.), 720.);
        assert_eq!(follow_delta(FollowEdge::Bottom, 1.), (0., 0.));
        assert_eq!(scene_push_dy(FollowEdge::Bottom, 1.), -720.);
        // Halfway, the two edges meet, so one page is handing off to the other.
        let history = follow_delta(FollowEdge::Top, 0.5).1;
        assert!((history + 720. - scene_push_dy(FollowEdge::Top, 0.5)).abs() < 0.1);
        let menu = follow_delta(FollowEdge::Bottom, 0.5).1;
        assert!((menu + scene_push_dy(FollowEdge::Bottom, 0.5)).abs() < 0.1);
        // The horizontal pages do not pick up a vertical shove.
        assert_eq!(scene_push_dy(FollowEdge::Right, 0.5), 0.);
    }

    #[test]
    fn swipes_need_distance_one_axis_and_speed() {
        assert_eq!(classify(0., 120., 200), Some(Swipe::Down));
        assert_eq!(classify(-150., 20., 200), Some(Swipe::Left));
        assert_eq!(classify(150., 10., 200), Some(Swipe::Right));
        assert_eq!(classify(0., -150., 200), Some(Swipe::Up));
        assert_eq!(classify(0., 60., 200), None);
        assert_eq!(classify(-60., 0., 200), None);
        assert_eq!(classify(90., 100., 200), None);
        assert_eq!(classify(0., 150., 2000), None);
    }

    #[test]
    fn swipes_open_backlog_and_pause_without_advancing() {
        use winit::event::MouseButton;
        let (mut ui, dir) = crate::ui::tests::temporary_ui("touch-swipes");
        ui.perform(Action::Jump("hill.00640".into()));
        ui.history.touch.enabled = true;
        let node = ui.engine.node().id.clone();
        let cursor = ui.director.cursor();
        let stroke = |ui: &mut Ui, from: (f32, f32), to: (f32, f32)| {
            ui.pointer_moved(from);
            ui.mouse_pressed(MouseButton::Left);
            ui.pointer_moved(((from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5));
            ui.pointer_moved(to);
            ui.mouse_released(MouseButton::Left, &[]);
        };
        // A sideways drag that is not a swipe is swallowed.
        stroke(&mut ui, (600., 300.), (650., 360.));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.director.cursor(), cursor);
        stroke(&mut ui, (600., 200.), (610., 360.));
        assert_eq!(ui.view, View::History);
        assert_eq!(ui.engine.node().id, node);
        ui.history.touch.enabled = true;
        ui.perform(Action::CloseHistory);
        ui.menu.tick(2000, true);
        // Left no longer opens pause, and it must not advance the line either.
        stroke(&mut ui, (400., 400.), (200., 410.));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.director.cursor(), cursor);
        // A downward drag shows history before the finger lifts, and the view stays Play.
        ui.pointer_moved((500., 80.));
        ui.mouse_pressed(MouseButton::Left);
        ui.pointer_moved((500., 280.));
        let mid = ui.frame();
        assert_eq!(ui.view, View::Play);
        assert!(
            ui.history.follow.is_some_and(|follow| follow.shown > 0.2),
            "the history band tracks the finger"
        );
        assert!(
            mid.text.iter().any(|text| text.id == "history_date"),
            "the history panel is already partly drawn"
        );
        assert!(mid.overlay_clip.is_some());
        ui.mouse_released(MouseButton::Left, &[]);
        assert_eq!(ui.view, View::History);
        ui.history.touch.enabled = true;
        ui.perform(Action::CloseHistory);
        ui.menu.tick(2000, true);
        // A rightward flick no longer opens pause, and it must not advance either.
        stroke(&mut ui, (200., 400.), (450., 410.));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.director.cursor(), cursor);
        // Pause rises with an upward flick. Rollback is not this gesture.
        stroke(&mut ui, (640., 560.), (640., 280.));
        assert_eq!(ui.view, View::Pause);
        assert_eq!(ui.engine.node().id, node);
        assert_eq!(ui.director.cursor(), cursor);
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn history_closes_from_the_bottom_and_the_list_still_scrolls() {
        use winit::event::MouseButton;
        let (mut ui, dir) = crate::ui::tests::temporary_ui("touch-history-close");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.history.touch.enabled = true;
        ui.perform(Action::Open(View::History));
        ui.menu.tick(1000, true);
        ui.frame();
        let stroke = |ui: &mut Ui, from: (f32, f32), to: (f32, f32)| {
            ui.pointer_moved(from);
            ui.mouse_pressed(MouseButton::Left);
            ui.pointer_moved(((from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5));
            ui.pointer_moved(to);
            ui.mouse_released(MouseButton::Left, &[]);
        };
        // Inside the list, an upward stroke scrolls (or is swallowed) and stays on history.
        let list = super::super::LIST;
        let inside = (list[0] + 80., list[1] + 80.);
        stroke(&mut ui, inside, (inside.0, inside.1 - 140.));
        assert_eq!(ui.view, View::History);
        // Below the list, the same upward flick closes.
        let bottom = (list[0] + 40., list[1] + list[3] + 36.);
        stroke(&mut ui, bottom, (bottom.0, bottom.1 - 160.));
        assert_eq!(ui.view, View::Play);
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn settings_voice_list_drags_and_a_right_swipe_closes() {
        use winit::event::MouseButton;
        let (mut ui, dir) = crate::ui::tests::temporary_ui("touch-settings");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.history.touch.enabled = true;
        ui.perform(Action::Open(View::Settings));
        ui.perform(Action::SettingsTab(3));
        ui.menu.tick(1000, true);
        ui.frame();
        let stroke = |ui: &mut Ui, from: (f32, f32), to: (f32, f32)| {
            ui.pointer_moved(from);
            ui.mouse_pressed(MouseButton::Left);
            ui.pointer_moved(((from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5));
            ui.pointer_moved(to);
            ui.mouse_released(MouseButton::Left, &[]);
        };
        stroke(&mut ui, (600., 360.), (600., 280.));
        assert_eq!(ui.view, View::Settings);
        assert!(ui.settings_design.voice_scroll_value() > 0.);
        stroke(&mut ui, (180., 400.), (420., 405.));
        assert_eq!(ui.view, View::Play);
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn reading_button(ui: &Ui, action: fn(&Action) -> bool) -> (f32, f32) {
        let [x, y, w, h] = ui
            .buttons
            .iter()
            .find(|button| action(&button.action))
            .expect("reading control")
            .rect;
        (x + w * 0.5, y + h * 0.5)
    }

    /// 26 px: past the 20 px touch-cancel distance, short of the 32 px empty-space slop.
    fn drift(from: (f32, f32), dx: f32, dy: f32) -> (f32, f32) {
        let to = (from.0 + dx, from.1 + dy);
        let distance = dx.hypot(dy);
        assert!(
            distance > 20. && distance < 32.,
            "drift {distance} is outside the cancel window"
        );
        to
    }

    fn stroke(ui: &mut Ui, from: (f32, f32), to: (f32, f32)) {
        use winit::event::MouseButton;
        ui.pointer_moved(from);
        ui.mouse_pressed(MouseButton::Left);
        ui.pointer_moved(to);
        ui.mouse_released(MouseButton::Left, &[]);
    }

    fn tap(ui: &mut Ui, at: (f32, f32)) {
        stroke(ui, at, at);
    }

    fn hold_typewriter(ui: &mut Ui) {
        ui.director.tick(500);
        ui.reveal_all = false;
        ui.settings.instant_text = false;
        ui.director.state.effects.message_instant = false;
        ui.director.state.message_started_ms = ui.director.now_ms;
        ui.frame();
        assert!(!ui.complete(), "the line should still be revealing");
    }

    #[test]
    fn a_cancelled_control_press_does_not_advance_and_a_blank_tap_does() {
        let (mut ui, dir) = crate::ui::tests::temporary_ui("touch-cancel-advance");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("hill.question".into()));
        ui.history.touch.enabled = true;
        hold_typewriter(&mut ui);
        let cursor = ui.director.cursor();
        let node = ui.engine.node().id.clone();
        let save = reading_button(&ui, |action| matches!(action, Action::Open(View::Save)));

        // A tap that does not drift still activates the button.
        tap(&mut ui, save);
        assert_eq!(ui.view, View::Save);
        ui.perform(Action::Back);
        ui.frame();
        assert_eq!(ui.view, View::Play);
        assert!(!ui.complete());
        let save = reading_button(&ui, |action| matches!(action, Action::Open(View::Save)));

        // Still on the button, but past the cancel distance: the control does not fire.
        stroke(&mut ui, save, drift(save, 26., 0.));
        assert_eq!(ui.view, View::Play);
        assert!(!ui.reveal_all);
        assert_eq!(ui.director.cursor(), cursor);

        // Off the button, inside the 20–32 px gap: the lift must not advance or reveal.
        stroke(&mut ui, save, drift(save, 10., -24.));
        assert_eq!(ui.view, View::Play);
        assert!(!ui.reveal_all);
        assert_eq!(ui.director.cursor(), cursor);
        assert_eq!(ui.engine.node().id, node);

        // A flick that starts on the same button is still a swipe.
        stroke(&mut ui, save, (save.0, save.1 + 120.));
        assert_eq!(ui.view, View::History);
        assert!(!ui.reveal_all);
        assert_eq!(ui.director.cursor(), cursor);
        ui.history.touch.enabled = true;
        ui.perform(Action::CloseHistory);
        ui.menu.tick(2000, true);
        ui.frame();
        assert_eq!(ui.view, View::Play);
        assert!(!ui.complete());

        let blank = (160., 240.);
        assert!(
            ui.buttons
                .iter()
                .all(|button| !contains(button.rect, blank)),
            "the blank tap landed on a control"
        );
        tap(&mut ui, blank);
        assert!(ui.reveal_all);
        assert_eq!(ui.director.cursor(), cursor);
        assert_eq!(ui.engine.node().id, node);

        let save = reading_button(&ui, |action| matches!(action, Action::Open(View::Save)));
        stroke(&mut ui, save, drift(save, 10., -24.));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.director.cursor(), cursor);

        tap(&mut ui, blank);
        assert_ne!(ui.director.cursor(), cursor);

        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_cancelled_choice_press_does_not_select_it() {
        use winit::event::MouseButton;
        let (mut ui, dir) = crate::ui::tests::temporary_ui("touch-cancel-choice");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Jump("chapter1.02520".into()));
        ui.perform(Action::Advance);
        assert_eq!(ui.director.choice_options().len(), 2);
        ui.history.touch.enabled = true;
        ui.frame();
        let node = ui.engine.node().id.clone();
        let choice = reading_button(&ui, |action| matches!(action, Action::Choice(0)));
        // Wide row: 26 px sideways is still over the choice, and past the cancel distance.
        stroke(&mut ui, choice, drift(choice, 26., 0.));
        assert_eq!(ui.view, View::Play);
        assert_eq!(ui.engine.node().id, node);
        assert_eq!(ui.director.choice_options().len(), 2);

        ui.pointer_moved(choice);
        ui.mouse_pressed(MouseButton::Left);
        ui.mouse_released(MouseButton::Left, &[]);
        assert_eq!(ui.engine.node().id, "chapter1.02900");

        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn desktop_drag_off_a_reading_button_still_reaches_advance() {
        let (mut ui, dir) = crate::ui::tests::temporary_ui("desktop-button-drag");
        assert!(!ui.history.touch.enabled);
        ui.perform(Action::Jump("hill.question".into()));
        hold_typewriter(&mut ui);
        let cursor = ui.director.cursor();
        let save = reading_button(&ui, |action| matches!(action, Action::Open(View::Save)));
        stroke(&mut ui, save, drift(save, 10., -24.));
        assert_eq!(ui.view, View::Play);
        assert!(ui.reveal_all);
        assert_eq!(ui.director.cursor(), cursor);
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn glide_slows_down_and_stops_at_the_ends() {
        let mut h = History {
            height: 5000.,
            scroll_y: 1000.,
            ..Default::default()
        };
        h.touch.velocity = 2.;
        h.tick_glide(16);
        assert!(h.scroll_y > 1000.);
        let v = h.touch.velocity;
        assert!(v > 0. && v < 2.);
        for _ in 0..400 {
            h.tick_glide(16);
        }
        assert!(!h.gliding());
        let resting = h.scroll_y;
        assert!(resting < h.max_scroll());
        h.touch.velocity = -GLIDE_MAX;
        for _ in 0..400 {
            h.tick_glide(16);
        }
        assert!(h.scroll_y >= 0. && h.scroll_y < resting);

        // A fling into the top edge pulls past it, then springs back to rest.
        h.scroll_y = 4.;
        h.touch.velocity = -1.5;
        h.tick_glide(16);
        assert!(h.scroll_y < 0., "overscroll {}", h.scroll_y);
        for _ in 0..120 {
            h.tick_glide(16);
        }
        assert!(h.scroll_y.abs() < 0.5, "rest {}", h.scroll_y);
        assert!(!h.gliding());
    }

    #[test]
    fn a_flick_toward_the_goal_covers_more_ground_than_a_still_release() {
        let (still, _) = {
            let mut shown = 0.18;
            let mut rate = 0.;
            for _ in 0..3 {
                (shown, rate) = spring_panel(shown, rate, 0., 16.);
            }
            (shown, rate)
        };
        let mut shown = 0.18;
        let mut rate = -0.003;
        for _ in 0..3 {
            (shown, rate) = spring_panel(shown, rate, 0., 16.);
        }
        assert!(shown < still, "flick {shown} still {still}");
    }
}
