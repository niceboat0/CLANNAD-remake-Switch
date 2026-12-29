//! The expansion title uses the margins of the game stage. Drawing, pointer
//! hits and spatial navigation all use this one layout in logical coordinates.
use super::*;
use crate::expansion_ui::Title as TitleStyle;
use crate::render::BOOK_TITLE_TEXTURE;
use crate::ui::settings_design::color;
use glyphon::Weight;
use unicode_segmentation::UnicodeSegmentation;
use winit::keyboard::NamedKey::*;

const ITEMS: [Action; 9] = [
    Action::Start(false),
    Action::Continue,
    Action::Open(View::Load),
    Action::Open(View::Timeline),
    Action::Open(View::BookGallery),
    Action::Open(View::MusicRoom),
    Action::Open(View::LegacyImport),
    Action::Open(View::Settings),
    Action::ReturnToMain,
];

#[derive(Default)]
pub(super) struct Title {
    pub(super) viewport: Option<Rect>,
    pub(super) compact: bool,
    resume: Option<String>,
    focus: usize,
    elapsed: u64,
    emphasis: [f32; ITEMS.len()],
}

struct Layout<'a> {
    style: &'a TitleStyle,
    bounds: Rect,
    portrait: bool,
    logo: Rect,
    primary: usize,
    reading_scale: f32,
    footer_scale: f32,
    divider: [f32; 2],
    items: [Rect; ITEMS.len()],
}

pub(super) fn centered(cx: f32, cy: f32, w: f32, h: f32) -> Rect {
    [cx - w / 2., cy - h / 2., w, h]
}

impl Title {
    fn layout<'a>(&self, style: &'a TitleStyle) -> Layout<'a> {
        let bounds = self.viewport.unwrap_or([0., 0., 1280., 720.]);
        let [x, y, w, h] = bounds;
        let portrait = h >= w;
        let narrow = w < h * 1.25;
        let axis = x + w * if portrait { 0.5 } else { style.axis };
        let (logo_y, scale, read_y, r) = if portrait {
            (0.51 * h - 177., 1.7, 0.61 * h - 3., 1.85)
        } else if narrow {
            (0.44 * h - 101., 1.18, 0.52 * h + 56., 1.18)
        } else {
            (0.48 * h - 101., 1.07, 0.52 * h + 64., 1.)
        };
        let scale = scale * style.logo_scale;
        let read_y = read_y + style.menu_offset_y;
        let logo_y = (logo_y + style.logo_offset_y).min(read_y - 44. * r - 110.5 * scale - 8.);
        let logo = centered(axis, y + logo_y, 498. * scale, 221. * scale);
        let mut items = [[0.; 4]; ITEMS.len()];
        let primary = usize::from(self.resume.is_some());
        let cy = read_y + y;
        items[primary] = centered(axis, cy, 480. * r, 88. * r);
        let dx = if primary == 1 { 88.5 * r } else { 0. };
        if primary == 1 {
            items[0] = centered(axis - dx, cy + 83. * r, 177. * r, 70. * r);
        }
        items[2] = centered(axis + dx, cy + 83. * r, 177. * r, 70. * r);

        let s = if portrait {
            2.04
        } else if self.compact {
            1.17
        } else {
            1.
        };
        let bottom = y + h;
        let divider = if portrait {
            for (i, cx) in [(3, -304.), (4, 0.), (5, 304.)] {
                items[i] = centered(axis + cx, bottom - 194., 296., 110.);
            }
            items[8] = centered(axis - 333., bottom - 84., 392., 110.);
            items[6] = centered(axis + 53., bottom - 84., 300., 110.);
            items[7] = centered(axis + 376., bottom - 84., 300., 110.);
            [axis - 116., bottom - 84.]
        } else {
            let cy = bottom - if self.compact { 48. } else { 43. };
            let inset = if self.compact { 30. } else { 42. };
            let right = x + w - inset;
            items[8] = centered(x + inset + 92. * s, cy, 184. * s, 60. * s);
            for (i, d) in [(3, 644.), (4, 513.), (5, 375.), (6, 205.), (7, 63.)] {
                items[i] = centered(right - d * s, cy, 126. * s, 60. * s);
            }
            [right - 290. * s, cy]
        };
        Layout {
            style,
            bounds,
            portrait,
            logo,
            primary,
            reading_scale: r,
            footer_scale: s,
            divider,
            items,
        }
    }

    pub(super) fn point(&mut self, p: (f32, f32), style: &TitleStyle) {
        if p == (-1., -1.) {
            return;
        }
        if let Some(i) = self
            .layout(style)
            .items
            .iter()
            .position(|&rect| rect[2] > 0. && contains(rect, p))
        {
            self.focus = i;
        }
    }

    fn navigate(&mut self, key: NamedKey, style: &TitleStyle) {
        let layout = self.layout(style);
        let main = &[layout.primary];
        let choices: &[usize] = if layout.primary == 1 { &[0, 2] } else { &[2] };
        let wide: &[&[usize]] = &[main, choices, &[8, 3, 4, 5, 6, 7]];
        let tall: &[&[usize]] = &[main, choices, &[3, 4, 5], &[8, 6, 7]];
        let rows = if layout.portrait { tall } else { wide };
        let row = rows
            .iter()
            .position(|r| r.contains(&self.focus))
            .unwrap_or(0);
        let current = rows[row];
        self.focus = match key {
            ArrowLeft | ArrowRight if row == 0 => {
                if key == ArrowLeft {
                    choices[0]
                } else {
                    2
                }
            }
            ArrowLeft | ArrowRight if current.len() == 1 => layout.primary,
            ArrowLeft | ArrowRight => {
                let col = current.iter().position(|&i| i == self.focus).unwrap_or(0);
                let shift = if key == ArrowRight {
                    1
                } else {
                    current.len() - 1
                };
                current[(col + shift) % current.len()]
            }
            _ => {
                let next = (row + if key == ArrowDown { 1 } else { rows.len() - 1 }) % rows.len();
                let center = |i: usize| layout.items[i][0] + layout.items[i][2] * 0.5;
                let x = center(self.focus);
                rows[next]
                    .iter()
                    .copied()
                    .min_by_key(|&i| (center(i) - x).abs().round() as u32)
                    .unwrap_or(layout.primary)
            }
        };
    }
}

impl Ui {
    pub(crate) fn book_viewport(&mut self, (scale, ox, oy): (f32, f32, f32)) {
        if scale <= 0. {
            return;
        }
        let w = 1280. + 2. * ox / scale;
        let h = 720. + 2. * oy / scale;
        self.book.cover.viewport = Some([-ox / scale, -oy / scale, w, h]);
        self.book.cover.compact = w * scale <= 1000. || h * scale <= 540.;
    }

    // Resolve the section exactly as the save album does. Read once on title
    // entry, never on redraw or while moving between buttons.
    fn book_bookmark(&self) -> Option<String> {
        let (save, _) = persistence::read_preview(&self.resume_path()).ok()?;
        if save.version != 1 || save.story_id != self.engine.story.id {
            return None;
        }
        let node = self.engine.node_by_id(&save.node_id)?;
        let date = save
            .direction
            .as_ref()
            .and_then(|d| d.state.date.split('·').next())
            .unwrap_or("")
            .trim();
        let scene = self.archive.scene_title(node).unwrap_or("").trim();
        let hint = [date, scene]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("　·　");
        let mut parts = hint.graphemes(true);
        let mut text = parts.by_ref().take(18).collect::<String>();
        if parts.next().is_some() {
            text.push('…')
        }
        Some(text)
    }

    pub(in crate::ui) fn book_can_resume(&self) -> bool {
        self.book.cover.resume.is_some()
    }

    pub(super) fn prepare_book_title(&mut self) {
        let resume = self.book_bookmark();
        let title = &mut self.book.cover;
        title.focus = usize::from(resume.is_some());
        title.resume = resume;
        title.elapsed = 0;
        title.emphasis.fill(0.);
        title.emphasis[title.focus] = 1.;
    }

    pub(in crate::ui) fn tick_book_title(&mut self, delta: u64) {
        let title = &mut self.book.cover;
        title.elapsed = title.elapsed.saturating_add(delta);
        let step = if self.settings.no_window_animation {
            1.
        } else {
            (delta as f32 / 195.).min(1.)
        };
        for (i, v) in title.emphasis.iter_mut().enumerate() {
            *v = (*v + if i == title.focus { step } else { -step }).clamp(0., 1.);
        }
    }

    pub(super) fn book_title_key(&mut self, key: NamedKey) -> Option<Signal> {
        match key {
            ArrowDown | ArrowUp | ArrowLeft | ArrowRight => {
                self.book.cover.navigate(key, &self.book.presentation.title)
            }
            Enter | Space => return Some(self.perform(ITEMS[self.book.cover.focus].clone())),
            Escape => return Some(Signal::ReturnToMain),
            _ => return None,
        }
        Some(Signal::None)
    }
}

// The upper 498 × 221 area is the wordmark. The lower strip contains the
// six navigation symbols and the two matching glints next to the lead action.
pub(super) fn ornament(f: &mut Frame, rect: Rect, part: Rect, tint: [f32; 4]) {
    f.image(rect, BOOK_TITLE_TEXTURE, tint[3]);
    let q = f.quads.last_mut().unwrap();
    q.tint = tint;
    q.bottom_tint = tint;
    q.uv = [
        part[0] / 512.,
        part[1] / 256.,
        part[2] / 512.,
        part[3] / 256.,
    ];
}

pub(super) fn rule(f: &mut Frame, accent: [u8; 3], x: f32, y: f32, width: f32, a: f32) {
    let clear = color(accent, 0.);
    let lit = color(accent, a);
    f.horizontal_gradient([x - width / 2., y, width / 2., 1.2], clear, lit);
    f.horizontal_gradient([x, y, width / 2., 1.2], lit, clear);
}

pub(super) fn caption(
    f: &mut Frame,
    id: &str,
    value: &str,
    [x, y, w, h]: Rect,
    size: f32,
    tracking: f32,
    ink: [u8; 4],
) {
    let family = f.fonts.family(FontTarget::Ui);
    let family = if family == DEFAULT_FAMILY {
        SERIF
    } else {
        family
    }
    .to_owned();
    let units = value
        .chars()
        .map(|c| if c.is_ascii() { 0.71 } else { 1. })
        .sum::<f32>();
    let size = (size * f.fonts.size_scale(FontTarget::Ui))
        .min(h / 1.5)
        .min(w / (units * (1. + tracking)).max(1.));
    f.styled_text(
        id,
        value,
        [x, y + (h - size * 1.5) * 0.5, w, size * 1.5 + 2.],
        size,
        ink,
        TextStyle {
            centered: true,
            tracking,
            weight: if tracking > 0.1 {
                Weight::SEMIBOLD
            } else {
                Weight::NORMAL
            },
            shadow: Some(([34, 17, 26, ink[3] / 2], [0., 1.6])),
            ..Default::default()
        },
    );
    let t = f.text.last_mut().unwrap();
    t.set_family_override(&family, FontTarget::Ui);
    t.font_size_is_final = true;
}

impl Layout<'_> {
    fn background(&self, f: &mut Frame, art: &clannad_remake::assets::Art, seconds: f32) {
        let [x, y, w, h] = self.bounds;
        let zoom = (w / art.size[0]).max(h / art.size[1]);
        let u = w / (art.size[0] * zoom);
        let v = h / (art.size[1] * zoom);
        f.image(self.bounds, art.texture, 1.);
        let bg = f.quads.last_mut().unwrap();
        bg.uv = [(1. - u) * 0.25, (1. - v) * 0.30, u, v];
        bg.shape = -1.;
        bg.rounding = [
            if self.portrait { 0.5 } else { self.style.axis },
            if self.portrait { 1. } else { 0. },
        ];
        bg.overlay_tint = [2.3 * u / w, 2.3 * v / h, 0., 0.];
        bg.bottom_overlay_tint = bg.overlay_tint;
        for i in 0..self.style.particles {
            let t = (seconds / (9 + i % 8) as f32 + i as f32 * 0.391).fract();
            let px = x + w * ((i * 107 + 35) % 1271) as f32 / 1280. + 46. * t - 8.;
            let py = y + h * ((i * i * 19 + i * 3 + 115) % 625) as f32 / 720. + 38. - 94. * t;
            let distance = ((px - self.logo[0] - self.logo[2] * 0.5) / (w * 0.29))
                .hypot((py - y - h * 0.5) / (h * 0.4));
            let alpha =
                (t * std::f32::consts::PI).sin().powi(2) * ((distance - 0.46) * 2.).clamp(0., 1.);
            if alpha < 0.02 {
                continue;
            }
            let d = if i % 7 == 2 { 4. } else { (i % 3 + 1) as f32 };
            f.glow(
                centered(px, py, 5. * d, 5. * d),
                [1., 0.56, 0.20, 0.35 * alpha],
                false,
            );
            f.glow(
                centered(px, py, 2. * d, 2. * d),
                [1., 0.92, 0.52, 0.84 * alpha],
                false,
            );
        }
    }

    fn footer(&self, f: &mut Frame, alpha: f32) {
        let [x, y, w, h] = self.bounds;
        let [dx, dy] = self.divider;
        let top = if self.portrait {
            y + h - 268.
        } else {
            dy - 40.
        };
        rule(
            f,
            self.style.accent,
            x + w * 0.5,
            top,
            w - 50.,
            0.31 * alpha,
        );
        f.rect(
            [
                dx,
                dy - 10. * self.footer_scale,
                1.2,
                20. * self.footer_scale,
            ],
            color(self.style.accent, 0.45 * alpha),
        );
    }

    fn button(&self, f: &mut Frame, i: usize, focus: f32, alpha: f32) {
        let [x, y, w, h] = self.items[i];
        let mut cx = x + w / 2.;
        let mut cy = y + h / 2.;
        let r = self.reading_scale;
        let s = self.footer_scale;
        let value = &self.style.labels[i];
        let [red, green, blue] = std::array::from_fn(|j| {
            (self.style.text[j] as f32 * (1. - focus) + self.style.accent[j] as f32 * focus) as u8
        });
        let ink = [red, green, blue, (alpha * 255.) as u8];
        let (width, size, tracking) = if i == self.primary {
            if self.primary == 1 {
                cy -= 16. * r
            }
            let strength = alpha * (0.5 + 0.5 * focus);
            for side in [-1., 1.] {
                let sx = cx + side * 112. * r;
                let sy = cy + 1. * r - focus * 2.;
                let fade = color(self.style.accent, 0.);
                let lit = color(self.style.accent, strength);
                let (start, left, right) = if side < 0. {
                    (sx - 115. * r, fade, lit)
                } else {
                    (sx, lit, fade)
                };
                f.horizontal_gradient([start, sy, 115. * r, 1.3 * r], left, right);
                f.glow(
                    centered(sx, sy, 33. * r, 33. * r),
                    [1., 0.56, 0.17, 0.4 * strength],
                    false,
                );
                ornament(
                    f,
                    centered(sx, sy, 14. * r, 14. * r),
                    [194., 226., 28., 28.],
                    color([255, 244, 203], strength),
                );
            }
            (200. * r, 33. * r, 0.19)
        } else if i <= 2 {
            if i == 2 && self.primary == 1 {
                f.rect(
                    [x, cy - 10. * r, 1.2 * r, 20. * r],
                    color(self.style.accent, 0.48 * alpha),
                );
            }
            (158. * r, if s > 1.1 { 25. } else { 22. } * r, 0.13)
        } else {
            let d = 21. * s;
            ornament(
                f,
                centered(x + 8. * s + d / 2., cy, d, d),
                [4. + 32. * (i - 3) as f32, 228., 24., 24.],
                color([255, 231, 187], alpha),
            );
            cx += 17. * s;
            (w - 37. * s, 18. * s, 0.04)
        };
        if i != self.primary && focus > 0. {
            rule(
                f,
                self.style.accent,
                cx,
                cy + size * 0.85,
                width * 0.88 * focus,
                alpha * focus,
            );
        }
        caption(
            f,
            &format!("book.cover.{i}"),
            value,
            centered(cx, cy - 2. * focus, width, h),
            size * self.style.font_scale,
            tracking,
            ink,
        );
    }
}

impl Ui {
    pub(super) fn draw_book_title(&mut self, f: &mut Frame) {
        let title = &self.book.cover;
        let layout = title.layout(&self.book.presentation.title);
        f.full_bleed = self.view == View::Title;
        let animate = !self.settings.no_window_animation;
        let t = title.elapsed as f32 / 1000.;
        let fade = |start: f32, duration: f32| {
            if animate {
                1. - (1. - (t - start) / duration).clamp(0., 1.).powi(3)
            } else {
                1.
            }
        };
        layout.background(f, self.title_art(), if animate { t } else { 0. });
        let a = fade(0., 0.85);
        let mut logo = layout.logo;
        logo[1] += 9. * (1. - a);
        let part = [0., 0., 498., 221.];
        let mut shadow = logo;
        shadow[1] += 2.;
        ornament(f, shadow, part, [0.02, 0.006, 0.01, a * 0.3]);
        ornament(f, logo, part, [1., 1., 1., a]);
        let reading = fade(0.16, 0.65);
        let footer = fade(0.23, 0.55);
        layout.footer(f, footer);
        for (i, &rect) in layout.items.iter().enumerate() {
            if rect[2] == 0. {
                continue;
            }
            let focus = if animate {
                title.emphasis[i]
            } else {
                f32::from(i == title.focus)
            };
            layout.button(f, i, focus, if i <= 2 { reading } else { footer });
            self.buttons.push(Button {
                rect,
                action: ITEMS[i].clone(),
            });
        }
        if let Some(hint) = title.resume.as_deref().filter(|s| !s.is_empty()) {
            let [x, y, w, _] = layout.items[1];
            let r = layout.reading_scale;
            caption(
                f,
                "book.bookmark",
                hint,
                [x, y + 54. * r, w, 35. * r],
                if title.compact { 21. } else { 17. } * r,
                0.065,
                [255, 242, 218, (reading * 255.) as u8],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_visible_action_has_a_unique_target_and_is_reachable() {
        for (w, h, compact) in [
            (1280., 720., false),
            (1280., 720., true),
            (1720., 720., true),
            (1280., 960., false),
            (1280., 1280., true),
            (1280., 2600., true),
        ] {
            for continuing in [false, true] {
                let mut title = Title {
                    resume: continuing.then(|| "6月28日".to_owned()),
                    viewport: Some([(1280. - w) / 2., (720. - h) / 2., w, h]),
                    compact,
                    ..Default::default()
                };
                let style = &TitleStyle {
                    axis: 0.71,
                    logo_scale: 1.,
                    ..Default::default()
                };
                let layout = title.layout(style);
                let mut expected = std::collections::BTreeSet::new();
                for (i, &[x, y, width, height]) in layout.items.iter().enumerate() {
                    if !continuing && i == 1 {
                        assert_eq!(width, 0.);
                        continue;
                    }
                    expected.insert(i);
                    assert!(width > 0. && height > 0.);
                    assert!(
                        contains(layout.bounds, (x, y))
                            && contains(layout.bounds, (x + width, y + height))
                    );
                    for other in &layout.items[..i] {
                        let [l, t, ow, oh] = *other;
                        assert!(
                            ow == 0.
                                || l + ow <= x + 0.01
                                || x + width <= l + 0.01
                                || t + oh <= y + 0.01
                                || y + height <= t + 0.01
                        );
                    }
                    title.point((x + width / 2., y + height / 2.), style);
                    assert_eq!(title.focus, i);
                }
                let mut next = vec![layout.primary];
                let mut visited = std::collections::BTreeSet::new();
                while let Some(i) = next.pop() {
                    if visited.insert(i) {
                        for key in [ArrowLeft, ArrowRight, ArrowUp, ArrowDown] {
                            title.focus = i;
                            title.navigate(key, style);
                            next.push(title.focus);
                        }
                    }
                }
                assert_eq!(visited, expected);
            }
        }
    }
}
