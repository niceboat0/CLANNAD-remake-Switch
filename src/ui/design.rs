//! Shared design language for the pause menu, settings, archive and extras pages.
//!
//! "Winter letter": one opaque ivory paper, deep slate-teal ink, a single sakura
//! accent, hairline rules and generous margins. Everything here is a flat quad or
//! a text run — no blur, no glow stacks, no per-frame allocation — so the same
//! composition runs at full rate on the Switch (Tegra X1) and on desktop.
//! Motion timings live in `motion.rs`; this module only owns geometry and colour.

use super::*;
use glyphon::Weight;

/// Serif face for headings (same face the extras pages already use).
pub(super) const SERIF: &str = "Noto Serif CJK SC";
/// Roman face for small latin captions.
pub(super) const ROMAN: &str = "EB Garamond";

/// Ivory paper. Panels are opaque: one quad, no translucency stack over the scene.
pub(super) const PAPER: [u8; 3] = [247, 243, 234];
/// Slightly deeper paper for inset wells (slider tracks, empty slots, tab rail).
pub(super) const PAPER_DEEP: [u8; 3] = [238, 231, 216];
/// Primary ink: deep slate-teal.
pub(super) const INK: [u8; 4] = [38, 54, 58, 255];
/// Secondary ink for captions and unfocused rows.
pub(super) const MUTED: [u8; 4] = [112, 124, 118, 255];
/// Sakura accent: focus bar, selected value, page markers. Used sparingly.
pub(super) const ACCENT: [u8; 3] = [176, 92, 110];
/// Pine accent for "on"/confirm states, echoing the extras green.
pub(super) const PINE: [u8; 3] = [44, 96, 80];
/// Hairline rule colour.
pub(super) const RULE: [u8; 3] = [205, 198, 182];

/// Page margin from the 1280×720 authoring edge.
pub(super) const MARGIN: f32 = 64.;
/// Corner radius shared by panels, cards and chips.
pub(super) const RADIUS: f32 = 10.;
/// Standard row height for list pages (pause, settings rows, extras rows).
pub(super) const ROW_H: f32 = 56.;
/// Gap between rows.
pub(super) const ROW_GAP: f32 = 6.;
/// Heading size / row label size / caption size.
pub(super) const TITLE_SIZE: f32 = 34.;
pub(super) const LABEL_SIZE: f32 = 23.;
pub(super) const CAPTION_SIZE: f32 = 16.;

/// sRGB byte colour → linear tint with alpha (tint uniforms are linear RGB).
pub(super) fn tint(rgb: [u8; 3], alpha: f32) -> [f32; 4] {
    let linear = rgb.map(|v| {
        let c = v as f32 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    [linear[0], linear[1], linear[2], alpha]
}

/// Ink colour with a 0..1 alpha applied.
pub(super) fn ink_alpha(mut ink: [u8; 4], alpha: f32) -> [u8; 4] {
    ink[3] = (ink[3] as f32 * alpha.clamp(0., 1.)) as u8;
    ink
}

/// Mix two sRGB colours; `t` 0 → `a`, 1 → `b`. Used for focus colour travel.
pub(super) fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0., 1.);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t) as u8,
    ]
}

/// Flat rounded rectangle. `border` > 0 draws only the rim (shader rounding mode).
pub(super) fn rounded(f: &mut Frame, rect: Rect, tint: [f32; 4], radius: f32, border: f32) {
    f.rect(rect, tint);
    f.quads.last_mut().unwrap().rounding = [radius, border];
}

/// The page paper: one opaque rounded panel plus a hairline rim. No shadow quad —
/// separation from the scene comes from the rim and the margin, which is free.
pub(super) fn paper(f: &mut Frame, rect: Rect, alpha: f32) {
    rounded(f, rect, tint(PAPER, alpha), RADIUS + 6., 0.);
    rounded(f, rect, tint(RULE, alpha * 0.9), RADIUS + 6., 1.);
}

/// Inset well (tab rail, slider track, empty slot).
pub(super) fn well(f: &mut Frame, rect: Rect, alpha: f32) {
    rounded(f, rect, tint(PAPER_DEEP, alpha), RADIUS, 0.);
}

/// Horizontal hairline rule.
pub(super) fn rule(f: &mut Frame, x: f32, y: f32, width: f32, alpha: f32) {
    f.rect([x, y, width, 1.], tint(RULE, alpha));
}

/// Focus treatment shared by every list: a soft accent wash that fades in with
/// `amount` (0..1, driven by motion::focus_blend) plus a 3px accent bar on the
/// left edge. One or two quads; skipped entirely when unfocused.
pub(super) fn focus_wash(f: &mut Frame, rect: Rect, amount: f32, alpha: f32) {
    if amount <= 0.001 {
        return;
    }
    rounded(f, rect, tint(ACCENT, alpha * 0.13 * amount), RADIUS, 0.);
    let bar_h = rect[3] - 16.;
    rounded(
        f,
        [rect[0] + 2., rect[1] + 8., 3., bar_h],
        tint(ACCENT, alpha * amount),
        1.5,
        0.,
    );
}

/// Serif heading text with the shared ink.
pub(super) fn heading(f: &mut Frame, id: &str, value: &str, rect: Rect, size: f32, alpha: f32) {
    f.styled_text(
        id,
        value,
        rect,
        size,
        ink_alpha(INK, alpha),
        TextStyle {
            weight: Weight::SEMIBOLD,
            tracking: 1.5,
            ..Default::default()
        },
    );
    f.text.last_mut().unwrap().set_fixed_font(SERIF);
}

/// Small roman caption (latin subtitles, page numbers, hints).
pub(super) fn caption(f: &mut Frame, id: &str, value: &str, rect: Rect, alpha: f32) {
    f.styled_text(
        id,
        value,
        rect,
        CAPTION_SIZE,
        ink_alpha(MUTED, alpha),
        TextStyle {
            tracking: 2.5,
            ..Default::default()
        },
    );
    f.text.last_mut().unwrap().set_fixed_font(ROMAN);
}

/// Page header: serif title left, roman caption under it, hairline below.
/// Returns the y where page content should start.
pub(super) fn page_header(
    f: &mut Frame,
    id_prefix: &str,
    title: &str,
    caption_text: &str,
    x: f32,
    y: f32,
    width: f32,
    alpha: f32,
) -> f32 {
    heading(
        f,
        &format!("{id_prefix}_title"),
        title,
        [x, y, width, 48.],
        TITLE_SIZE,
        alpha,
    );
    if !caption_text.is_empty() {
        caption(
            f,
            &format!("{id_prefix}_caption"),
            caption_text,
            [x + 2., y + 46., width, 24.],
            alpha,
        );
    }
    rule(f, x, y + 78., width, alpha);
    // Short accent segment on the rule, under the title's first characters.
    f.rect([x, y + 78., 56., 2.], tint(ACCENT, alpha));
    y + 96.
}
