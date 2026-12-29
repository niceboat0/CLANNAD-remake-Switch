use super::*;
use crate::render::UiIcon;
use crate::ui::settings_design::{color, line};
use cover::{caption, centered, ornament, rule};
use unicode_segmentation::UnicodeSegmentation;

fn sparkle(f: &mut Frame, x: f32, y: f32, d: f32) {
    f.glow(
        centered(x, y, d * 2.7, d * 2.7),
        color([254, 166, 67], 0.69),
        false,
    );
    ornament(
        f,
        centered(x, y, d, d),
        [194., 226., 28., 28.],
        color([255, 246, 200], 1.),
    );
}

impl MapStyle {
    fn rule(&self, f: &mut Frame, x: f32, y: f32, width: f32, a: f32) {
        rule(f, self.accent, x, y, width, a);
    }

    fn diamond(&self, f: &mut Frame, x: f32, y: f32, d: f32, alpha: f32) {
        f.rect(centered(x, y, d, d), color(self.accent, alpha));
        let q = f.quads.last_mut().unwrap();
        q.rotation = std::f32::consts::FRAC_PI_4;
        q.pivot = [x, y];
    }

    fn stroke(&self, f: &mut Frame, [x, y, w, h]: Rect, a: f32) {
        let tint = color(self.accent, a);
        for r in [
            [x, y, w, 1.],
            [x, y + h - 1., w, 1.],
            [x, y, 1., h],
            [x + w - 1., y, 1., h],
        ] {
            f.rect(r, tint);
        }
    }

    fn arrow(&self, f: &mut Frame, x: f32, y: f32, d: f32, a: f32) {
        for sign in [-1., 1.] {
            line(f, [x - d, y + sign * d], [x, y], color(self.accent, a));
        }
    }

    fn branch(&self, f: &mut Frame, from: [f32; 2], to: [f32; 2], solid: bool) {
        let mut a = from;
        let count = if from[1] == to[1] && solid { 1 } else { 20 };
        for j in 1..=count {
            let t = j as f32 / count as f32;
            let b = [
                from[0] + (to[0] - from[0]) * t,
                from[1]
                    + (to[1] - from[1])
                        * if self.curved_links {
                            t * t * (3. - 2. * t)
                        } else {
                            t
                        },
            ];
            if solid || !self.dashed_links || j % 2 == 1 {
                line(
                    f,
                    a,
                    b,
                    color(
                        if solid { self.accent } else { [246, 223, 215] },
                        if solid { 0.94 } else { 0.55 },
                    ),
                );
            }
            a = b;
        }
    }
}

fn left(f: &mut Frame, id: &str, s: &str, rect: Rect, size: f32, ink: [u8; 4]) {
    let max = (rect[2] / size) as usize;
    let mut chars = s.graphemes(true);
    let mut label: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        label.truncate(
            label
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i),
        );
        label.push('…');
    }
    caption(f, id, &label, rect, size, 0.02, ink);
    f.text.last_mut().unwrap().style.centered = false;
}

struct Layout {
    bounds: Rect,
    canvas: Rect,
    s: f32,
    portrait: bool,
    feet: f32,
}

impl Layout {
    fn new(cover: &cover::Title) -> Self {
        let bounds = cover.viewport.unwrap_or([0., 0., 1280., 720.]);
        let [x, y, w, h] = bounds;
        let portrait = h >= w;
        let s = if portrait {
            1.85
        } else if cover.compact || w < h * 1.45 {
            1.12
        } else {
            1.
        };
        let top = y + if portrait { 243. } else { 180. } * s;
        let feet = y + h - if portrait { 238. } else { 136. } * s;
        Self {
            bounds,
            canvas: [x, top, w, feet - top],
            s,
            portrait,
            feet,
        }
    }
    fn background(&self, f: &mut Frame, art: &clannad_remake::assets::Art, style: &MapStyle) {
        let [x, y, w, h] = self.bounds;
        let zoom = (w / art.size[0]).max(h / art.size[1]);
        let u = w / (art.size[0] * zoom);
        let v = h / (art.size[1] * zoom);
        f.full_bleed = true;
        f.image(self.bounds, art.texture, 1.);
        let q = f.quads.last_mut().unwrap();
        q.uv = [(1. - u) * 0.5, (1. - v) * 0.32, u, v];
        q.shape = -1.;
        q.rounding = [0., 2.];
        q.overlay_tint = [1.45 * u / w, 1.45 * v / h, 0., 0.];
        q.bottom_overlay_tint = q.overlay_tint;
        for i in 1..47 {
            let cx = x + w * ((i * 347) % 953) as f32 / 953.;
            let cy = y + h * (0.15 + 0.63 * ((i * i * 173) % 1013) as f32 / 1013.);
            let d = if i % 5 == 0 { 26. } else { 15. };
            f.glow(centered(cx, cy, d, d), color(style.accent, 0.19), false);
            f.glow(
                centered(cx, cy, d * 0.19, d * 0.19),
                color(style.accent, 0.58),
                false,
            );
        }
    }
}

fn hit(buttons: &mut Vec<Button>, rect: Rect, control: Control) {
    buttons.push(Button {
        rect,
        action: Action::BookMap(control),
    });
}

impl Map {
    // Connect actual exits, including skips over sibling paths and returns
    // to a menu. A line crossing the viewport must survive off-screen culling.
    fn links(&self, f: &mut Frame, dx: f32, cy: f32) {
        let [left, top, w, h] = self.canvas;
        let s = self.scale;
        for (i, card) in self.path.iter().enumerate() {
            let row = &self.scenes[i];
            for e in &row.exits {
                let target = self.path[e.to];
                let from_x = dx
                    + (card.x + card.width / 2. + if e.answer.is_some() { 286. } else { 0. }) * s;
                let to_x = dx + (target.x - target.width / 2.) * s;
                if from_x.min(to_x) > left + w + 45. * s || from_x.max(to_x) < left - 45. * s {
                    continue;
                }
                let dy = card.y
                    + e.answer
                        .map_or(0., |j| self.style.answer_y(j, row.answers.len()));
                let from = [from_x, cy + dy * s];
                let to = [to_x, cy + target.y * s];
                let focus = self.selected == i && self.answer == e.answer;
                let solid = e.visited || focus;
                if to_x >= from_x && (e.to == i + 1 || to_x - from_x <= 80. * s) {
                    self.style.branch(f, from, to, solid);
                    if e.answer.is_none() && card.y == target.y {
                        self.style.diamond(
                            f,
                            (from_x + to_x) / 2.,
                            from[1],
                            5. * s,
                            if solid { 1. } else { 0.54 },
                        );
                    }
                } else {
                    let back = e.to <= i;
                    let above = back || dy < 0. || (dy == 0. && e.to.abs_diff(i) % 2 == 0);
                    let gutter = (149. + 8. * ((i + e.to) % 3) as f32) * s;
                    let rail = if above {
                        (cy - gutter).max(top + 7.)
                    } else {
                        (cy + gutter).min(top + h - 7.)
                    };
                    let a = from_x + 28. * s;
                    let b = to_x - 26. * s;
                    self.style.branch(f, from, [a, rail], solid);
                    let lo = a.min(b).max(left);
                    let hi = a.max(b).min(left + w);
                    if hi > lo {
                        line(
                            f,
                            [lo, rail],
                            [hi, rail],
                            color(self.style.accent, if solid { 0.88 } else { 0.37 }),
                        );
                        if back && hi - lo > 21. * s {
                            self.style.arrow(f, (hi + lo) / 2., rail, -5. * s, 0.86);
                        }
                    }
                    self.style.branch(f, [b, rail], to, solid);
                    self.style.diamond(f, b, rail, 4.5 * s, 0.8);
                }
            }
        }
    }

    fn header(
        &self,
        f: &mut Frame,
        l: &Layout,
        buttons: &mut Vec<Button>,
        cursor: (f32, f32),
        back_label: &str,
    ) {
        let [x, y, w, _] = l.bounds;
        let s = l.s;
        let cy = y + 44. * s;
        let right = x + w - 44. * s;
        ornament(
            f,
            centered(x + 133. * s, cy, 166. * s, 53. * s),
            [0., 0., 512., 165.],
            color([255, 245, 225], 1.),
        );
        f.rect(
            [x + 236. * s, cy - 12. * s, 1., 24. * s],
            color(self.style.accent, 0.4),
        );
        caption(
            f,
            "book.map.name",
            &self.style.heading,
            centered(x + 327. * s, cy, 155. * s, 56. * s),
            26. * s,
            0.09,
            self.style.text,
        );
        let back = centered(right - 61. * s, cy, 138. * s, 54. * s);
        let hover = contains(back, cursor);
        buttons.push(Button {
            rect: back,
            action: Action::Back,
        });
        ornament(
            f,
            centered(right - 104. * s, cy, 21. * s, 21. * s),
            [164., 228., 24., 24.],
            color(self.style.accent, 1.),
        );
        caption(
            f,
            "book.map.back",
            back_label,
            centered(right - 46. * s, cy, 91. * s, 43. * s),
            18. * s,
            0.05,
            if hover {
                self.style.focus
            } else {
                self.style.text
            },
        );
        if hover {
            self.style
                .rule(f, right - 61. * s, cy + 19. * s, 126. * s, 0.9);
        }
        let top = if l.portrait { cy + 60. * s } else { cy };
        let end = if l.portrait {
            x + w / 2. + 228. * s
        } else {
            right - 138. * s
        };
        self.style
            .rule(f, x + w / 2., top + 43. * s, w * 0.96, 0.58);
        if self.path.is_empty() {
            return;
        }
        let mid = end - if self.current.is_some() { 240. } else { 96. } * s;
        let sx = mid - 158. * s;
        let shield = centered(sx, top, 143. * s, 52. * s);
        hit(buttons, shield, Control::Shield);
        let hot = contains(shield, cursor);
        let lit = self.shield || hot;
        let mx = sx - 42. * s;
        self.style.stroke(
            f,
            centered(mx, top, 15. * s, 15. * s),
            if lit { 1. } else { 0.65 },
        );
        if self.shield {
            self.style.diamond(f, mx, top, 7. * s, 1.);
        }
        caption(
            f,
            "book.map.shield",
            "防剧透",
            centered(sx + 11. * s, top, 83. * s, 42. * s),
            18. * s,
            0.06,
            if lit {
                self.style.focus
            } else {
                self.style.text
            },
        );
        if hot {
            self.style.rule(f, sx, top + 20. * s, 115. * s, 0.92);
        }
        f.rect(
            [mid - 86. * s, top - 12. * s, 1., 24. * s],
            color(self.style.accent, 0.32),
        );
        for (i, dx) in [(-1, -50.), (1, 50.)] {
            let cx = mid + dx * s;
            let r = centered(cx, top, 45. * s, 51. * s);
            if contains(r, cursor) {
                f.glow(r, color(self.style.accent, 0.25), false);
            }
            hit(buttons, r, Control::Zoom(i));
            f.rect(
                centered(cx, top, 13. * s, 1.4 * s),
                color(self.style.accent, 1.),
            );
            if i > 0 {
                f.rect(
                    centered(cx, top, 1.4 * s, 13. * s),
                    color(self.style.accent, 1.),
                );
            }
        }
        let zoom = centered(mid, top, 54. * s, 39. * s);
        caption(
            f,
            "book.map.zoom",
            &format!("{}%", self.zoom),
            zoom,
            17. * s,
            0.,
            self.style.text,
        );
        hit(buttons, zoom, Control::Zoom(0));
        if self.current.is_some() {
            for cx in [end - 154. * s, end] {
                f.rect(
                    [cx, top - 12. * s, 1., 24. * s],
                    color(self.style.accent, 0.32),
                );
            }
            let locate = centered(end - 78. * s, top, 149. * s, 53. * s);
            let hover = contains(locate, cursor);
            hit(buttons, locate, Control::Locate);
            let cx = end - 120. * s;
            f.glow(
                centered(cx, top, 18. * s, 18. * s),
                color(self.style.accent, 1.),
                true,
            );
            self.style.diamond(f, cx, top, 4. * s, 1.);
            for a in [-1., 1.] {
                f.rect(
                    centered(cx + a * 8. * s, top, 5. * s, 1.3 * s),
                    color(self.style.accent, 1.),
                );
                f.rect(
                    centered(cx, top + a * 8. * s, 1.3 * s, 5. * s),
                    color(self.style.accent, 1.),
                );
            }
            caption(
                f,
                "book.map.locate",
                "定位当前",
                centered(end - 62. * s, top, 90. * s, 41. * s),
                18. * s,
                0.04,
                if hover {
                    self.style.focus
                } else {
                    self.style.text
                },
            );
            if hover {
                self.style
                    .rule(f, end - 78. * s, top + 19. * s, 135. * s, 0.9);
            }
        }

        let day = self.day();
        let long_dates = self.days[day.saturating_sub(8)..(day + 9).min(self.days.len())]
            .iter()
            .any(|&i| self.scenes[i].date.starts_with("After"));
        let spacing = if long_dates { 142. } else { 98. };
        let count = self
            .days
            .len()
            .min(((w / s - 180.) / spacing).floor().max(1.) as usize);
        let first = day.saturating_sub(count / 2).min(self.days.len() - count);
        let step = ((w - 192. * s) / count as f32).min((spacing + 18.) * s);
        let base = top + 115. * s;
        self.style.rule(f, x + w / 2., base, w - 106. * s, 0.77);
        for (cx, d, delta) in [
            (x + 72. * s, day.checked_sub(1), -7.),
            (
                x + w - 72. * s,
                (day + 1 < self.days.len()).then_some(day + 1),
                7.,
            ),
        ] {
            if self.days.len() > 1 {
                self.style.arrow(
                    f,
                    cx,
                    base - 19. * s,
                    delta * s,
                    if d.is_some() { 0.96 } else { 0.26 },
                );
            }
            if let Some(day) = d {
                hit(
                    buttons,
                    centered(cx, base - 18. * s, 42. * s, 60. * s),
                    Control::Day(day),
                );
            }
        }
        for d in first..first + count {
            let cx = x + w * 0.5 + (d as f32 - first as f32 - (count - 1) as f32 / 2.) * step;
            let r = centered(cx, base - 22. * s, step, 72. * s);
            let active = d == day;
            let lit = active || contains(r, cursor);
            let label = &self.scenes[self.days[d]].date;
            caption(
                f,
                &format!("book.map.date{d}"),
                label,
                centered(cx, base - 33. * s, step - 6. * s, 40. * s),
                if active { 20. } else { 17. } * s,
                0.05,
                if lit {
                    self.style.focus
                } else {
                    self.style.text
                },
            );
            if active {
                f.glow(
                    centered(cx, base, 64. * s, 54. * s),
                    color([255, 169, 72], 0.48),
                    false,
                );
                self.style.diamond(f, cx, base, 16. * s, 1.);
                let y = base;
                f.rect(centered(cx, y, 14. * s, 14. * s), color([93, 53, 49], 1.));
                let q = f.quads.last_mut().unwrap();
                q.rotation = std::f32::consts::FRAC_PI_4;
                q.pivot = [cx, base];
            }
            self.style.diamond(
                f,
                cx,
                base,
                if lit { 8. } else { 5. } * s,
                if lit { 1. } else { 0.72 },
            );
            hit(buttons, r, Control::Day(d));
        }
    }

    fn footer(&self, f: &mut Frame, l: &Layout, buttons: &mut Vec<Button>, cursor: (f32, f32)) {
        let [x, _, w, _] = l.bounds;
        let s = l.s;
        let y = l.feet;
        let left_x = x + 66. * s;
        let row = &self.scenes[self.destination()];
        let title = row.label(self.shield);
        let hidden = self.shield && row.visit.is_none();
        let can_read = self.bookmark().is_some();
        self.style.rule(f, x + w / 2., y, w * 0.97, 0.79);
        let text_width = w - if l.portrait { 132. } else { 400. } * s;
        let day_w = ((row.date.chars().count() as f32) * 19. + 24.).min(178.) * s;
        let cy = y + 46. * s;
        let edge = left_x + day_w;
        f.rect(
            [left_x, cy - 7. * s, 16. * s, 14. * s],
            color([51, 28, 47], 0.7),
        );
        self.style
            .stroke(f, [left_x, cy - 7. * s, 16. * s, 14. * s], 1.);
        f.rect(
            [left_x, cy - 3. * s, 16. * s, 1.],
            color(self.style.accent, 1.),
        );
        for i in [4., 12.] {
            f.rect(
                [left_x + i * s, cy - 10. * s, 1.4 * s, 5. * s],
                color(self.style.accent, 1.),
            );
        }
        caption(
            f,
            "book.map.when",
            &row.date,
            centered(left_x + 19. * s + day_w / 2., cy, day_w - 8. * s, 44. * s),
            19. * s,
            0.025,
            self.style.focus,
        );
        f.rect(
            [edge + 27. * s, cy - 10. * s, 1., 20. * s],
            color(self.style.accent, 0.35),
        );
        left(
            f,
            "book.map.section",
            title,
            [
                edge + 45. * s,
                cy - 26. * s,
                text_width - day_w - 45. * s,
                52. * s,
            ],
            25. * s * self.style.font_scale,
            self.style.text,
        );
        if row.menu_seen {
            let count = row.answers.iter().filter(|a| a.taken).count();
            let start = edge + 74. * s + row.title.chars().count() as f32 * 27. * s;
            if start + 148. * s < left_x + text_width {
                left(
                    f,
                    "book.map.count",
                    &format!("已选过 {count} / {}", row.answers.len()),
                    [start, cy - 17. * s, 185. * s, 34. * s],
                    16. * s,
                    self.style.focus,
                );
            }
        }
        let choice = self.answer.map(|j| &self.scenes[self.selected].answers[j]);
        let line = match choice {
            _ if hidden => "读到这里后，将显示场景画面和对白。",
            Some(a) if !self.scenes[self.selected].menu_seen && !self.shield => &a.label,
            Some(_) if !self.scenes[self.selected].menu_seen => "读到选择处后，将显示选项内容。",
            Some(a) if !a.taken => "尚未选择过这项。回到选择处，可以尝试这条分支。",
            Some(a) if a.child.is_none() => "已选择过这项，后续场景尚未记录。",
            _ => &row.line,
        };
        left(
            f,
            "book.map.quote",
            line,
            [left_x, y + 68. * s, text_width, 42. * s],
            19. * s,
            [248, 230, 220, 255],
        );
        let cx = if l.portrait {
            x + w / 2.
        } else {
            x + w - 185. * s
        };
        let cy = y + if l.portrait { 167. } else { 66. } * s;
        let r = centered(cx, cy, 249. * s, 69. * s);
        if !can_read {
            self.style.diamond(f, cx - 61. * s, cy, 5. * s, 0.67);
            caption(
                f,
                "book.map.locked",
                "尚未读到",
                r,
                20. * s,
                0.09,
                [242, 223, 202, 216],
            );
            self.style.diamond(f, cx + 61. * s, cy, 5. * s, 0.67);
            return;
        }
        let hover = contains(r, cursor);
        if hover {
            f.glow(
                centered(cx, cy, 304. * s, 83. * s),
                color(self.style.accent, 0.22),
                false,
            );
        }
        for d in [-31., 31.] {
            self.style
                .rule(f, cx, cy + d * s, 244. * s, if hover { 1. } else { 0.75 });
        }
        ornament(
            f,
            centered(cx - 89. * s, cy, 23. * s, 23. * s),
            [100., 228., 24., 24.],
            color(self.style.accent, 1.),
        );
        let label = if row.menu_seen {
            "回到选择处"
        } else {
            "从这里阅读"
        };
        caption(
            f,
            "book.map.read",
            label,
            centered(cx, cy, 149. * s, 52. * s),
            23. * s,
            0.08,
            if hover {
                self.style.text
            } else {
                self.style.focus
            },
        );
        self.style.arrow(f, cx + 94. * s, cy, 6.5 * s, 1.);
        f.rect(
            [cx + 78. * s, cy, 16. * s, 1.3],
            color(self.style.accent, 1.),
        );
        hit(buttons, r, Control::Read);
    }
}

impl Ui {
    pub(in crate::ui::book) fn draw_book_timeline(&mut self, f: &mut Frame) {
        let l = Layout::new(&self.book.cover);
        let style = &self.book.map.style;
        let background = style
            .background
            .as_deref()
            .and_then(clannad_remake::assets::art)
            .unwrap_or_else(|| self.title_art());
        l.background(f, background, style);
        let map = &mut self.book.map;
        let previous = self.navigation.last().copied().unwrap_or(self.previous);
        let home = previous == View::Title;
        let back_label = match previous {
            View::Title => "返回标题",
            View::Pause => "返回菜单",
            _ => "返回剧情",
        };
        let [x, y, w, h] = l.canvas;
        let cy = y + h * 0.48;
        let cx = x + w / 2.;
        if map.canvas != l.canvas {
            map.canvas = l.canvas;
            map.scale = map.zoom as f32 * 0.01 * l.s.min(h / 374.);
            map.focus();
            map.center = map.target;
        }
        map.header(f, &l, &mut self.buttons, self.cursor, back_label);
        if map.path.is_empty() {
            let s = l.s;
            sparkle(f, cx, cy - 76. * s, 29. * s);
            caption(
                f,
                "book.map.empty",
                "还没有阅读记录",
                centered(cx, cy - 22. * s, 450. * s, 68. * s),
                30. * s,
                0.09,
                map.style.text,
            );
            caption(
                f,
                "book.map.hint",
                "读过的场景和做过的选择会留在这里。",
                centered(cx, cy + 30. * s, 515. * s, 48. * s),
                19. * s,
                0.04,
                map.style.text,
            );
            let r = centered(cx, cy + 114. * s, 245. * s, 67. * s);
            caption(
                f,
                "book.map.begin",
                if home { "开始故事" } else { back_label },
                r,
                24. * s,
                0.12,
                map.style.focus,
            );
            map.style.rule(
                f,
                cx,
                r[1] + r[3],
                r[2],
                if contains(r, self.cursor) { 1. } else { 0.6 },
            );
            self.buttons.push(Button {
                rect: r,
                action: if home {
                    Action::Start(false)
                } else {
                    Action::Back
                },
            });
            return;
        }
        let scale = map.scale;
        let dx = cx - map.center * scale;
        map.links(f, dx, cy);
        let start = map.path.partition_point(|c| dx + (c.x + 504.) * scale < x);
        for card in map.path.iter().skip(start) {
            let mx = dx + card.x * scale;
            let width = card.width * scale;
            if mx - width / 2. > x + w {
                break;
            }
            let i = card.scene;
            let row = &map.scenes[i];
            let right = mx + width / 2.;
            let small = card.small;
            let cy = cy + card.y * scale;
            if !row.answers.is_empty() {
                let origin = right + 18. * scale;
                line(f, [right, cy], [origin, cy], color(map.style.accent, 0.9));
                for (j, a) in row.answers.iter().enumerate() {
                    let selected = map.selected == i && map.answer == Some(j);
                    let ay = cy + map.style.answer_y(j, row.answers.len()) * scale;
                    let label = if map.shield && !row.menu_seen {
                        format!("选项 {}", j + 1)
                    } else {
                        a.label.clone()
                    };
                    let ax = right + 178. * scale;
                    let r = centered(ax, ay, 216. * scale, 50. * scale);
                    let hover = !map.dragged && contains(r, self.cursor);
                    map.style.branch(f, [origin, cy], [r[0], ay], a.taken);
                    map.style
                        .diamond(f, r[0], ay, 5. * scale, if a.taken { 1. } else { 0.6 });
                    map.style.diamond(
                        f,
                        r[0] + r[2],
                        ay,
                        5. * scale,
                        if a.taken { 1. } else { 0.62 },
                    );
                    let ink = if selected || hover {
                        map.style.focus
                    } else if a.taken {
                        map.style.text
                    } else {
                        [224, 211, 217, 235]
                    };
                    f.rect(
                        r,
                        color(
                            if selected || hover {
                                map.style.choice_focus
                            } else {
                                map.style.choice
                            },
                            0.62,
                        ),
                    );
                    for edge in [r[1], r[1] + r[3]] {
                        map.style.rule(
                            f,
                            ax,
                            edge,
                            r[2] * 1.06,
                            if selected || hover {
                                1.
                            } else if a.taken {
                                0.76
                            } else {
                                0.38
                            },
                        );
                    }
                    let ix = ax - (label.chars().count() as f32 * 9.2 + 7.).min(93.) * scale;
                    if a.taken {
                        let mark = color(map.style.accent, 1.);
                        line(
                            f,
                            [ix - 6. * scale, ay],
                            [ix - 2. * scale, ay + 4. * scale],
                            mark,
                        );
                        line(
                            f,
                            [ix - 2. * scale, ay + 4. * scale],
                            [ix + 7. * scale, ay - 5. * scale],
                            mark,
                        );
                    } else {
                        let tint = color([238, 223, 222], 0.83);
                        for sign in [-1., 1.] {
                            line(
                                f,
                                [ix + sign * 4. * scale, ay - 2. * scale],
                                [ix + sign * 4. * scale, ay - 6. * scale],
                                tint,
                            );
                            line(
                                f,
                                [ix + sign * 4. * scale, ay - 6. * scale],
                                [ix, ay - 8. * scale],
                                tint,
                            );
                            line(
                                f,
                                [ix + sign * 5.5 * scale, ay - 2. * scale],
                                [ix + sign * 5.5 * scale, ay + 6. * scale],
                                tint,
                            );
                        }
                        for d in [-2., 6.] {
                            line(
                                f,
                                [ix - 6. * scale, ay + d * scale],
                                [ix + 6. * scale, ay + d * scale],
                                tint,
                            );
                        }
                    }
                    caption(
                        f,
                        &format!("book.map.ans.{i}.{j}"),
                        &label,
                        centered(ax + 11. * scale, ay, 179. * scale, 42. * scale),
                        18. * scale * map.style.font_scale,
                        0.02,
                        ink,
                    );
                    hit(&mut self.buttons, r, Control::Pick(i, Some(j)));
                }
                map.style.diamond(f, origin, cy, 9. * scale, 1.);
            }

            if right < x {
                continue;
            }
            let selected = map.selected == i && map.answer.is_none();
            let current = map.current == Some(i);
            let height = width * 9. / 16.;
            let rect = centered(mx, cy, width, height);
            let area = [
                rect[0],
                rect[1],
                width,
                height + if small { 32. } else { 47. } * scale,
            ];
            let hover = !map.dragged && contains(area, self.cursor);
            let lit = selected || hover;
            if lit {
                f.glow(
                    centered(mx, cy, width * 1.58, height * 1.94),
                    color([252, 170, 88], 0.35),
                    false,
                );
            }
            let hidden = map.shield && row.visit.is_none();
            f.rect(
                rect,
                color(map.style.card, if hidden { 0.72 } else { 0.95 }),
            );
            if hidden {
                let d = if small { 0.76 } else { 1. } * scale;
                f.glow(
                    centered(mx, cy, 85. * d, 60. * d),
                    color(map.style.accent, 0.09),
                    false,
                );
                map.style
                    .stroke(f, centered(mx, cy + 4. * d, 19. * d, 13. * d), 0.86);
                let mut p = [mx - 6. * d, cy - 2. * d];
                for j in 1..=12 {
                    let t = j as f32 * std::f32::consts::PI / 12.;
                    let q = [mx - 6. * t.cos() * d, cy - (2. + 10. * t.sin()) * d];
                    line(f, p, q, color(map.style.accent, 0.91));
                    p = q;
                }
                map.style.diamond(f, mx, cy + 4. * d, 3.4 * d, 0.82);
                for sign in [-1., 1.] {
                    map.style.rule(f, mx + sign * 44. * d, cy, 39. * d, 0.45);
                }
            } else {
                let visit = row.visit.and_then(|v| self.timeline.journal.visits.get(v));
                let message = visit.map_or(row.message.as_str(), |v| v.message.as_str());
                if let Some(node) = self.engine.node_by_id(message) {
                    let picture = if let Some(v) = visit {
                        timeline::visit_picture(node, v, rect)
                    } else {
                        let mut stage = Frame::default();
                        draw_stage(&mut stage, &node.background, &node.portraits, 1.);
                        stage
                            .quads
                            .into_iter()
                            .filter_map(|q| archive::thumbnail_quad(q, rect, 0.5))
                            .collect()
                    };
                    for mut q in picture {
                        q.thumbnail = q.texture != 0;
                        f.quads.push(q);
                    }
                }
            }
            map.style.stroke(f, rect, if lit { 1. } else { 0.46 });
            if lit {
                map.style
                    .stroke(f, centered(mx, cy, width + 10., height + 10.), 0.97);
                sparkle(f, rect[0] - 5., rect[1] - 5., 15.);
                sparkle(f, right + 5., cy + height / 2. + 5., 15.);
            }
            if current {
                let bx = right - 27. * scale;
                let top = rect[1] - 6. * scale;
                f.rect(
                    [bx - 15. * scale, top, 30. * scale, 54. * scale],
                    color([255, 228, 168], 0.99),
                );
                for (n, ch) in ["当", "前"].iter().enumerate() {
                    caption(
                        f,
                        &format!("book.map.now.{n}"),
                        ch,
                        centered(
                            bx,
                            top + (16. + n as f32 * 21.) * scale,
                            29. * scale,
                            28. * scale,
                        ),
                        16. * scale,
                        0.,
                        [94, 44, 38, 255],
                    );
                    f.text.last_mut().unwrap().style.shadow = None;
                }
            }
            let title = row.label(map.shield);
            let ty = cy
                + height / 2.
                + (if small {
                    19.
                } else if lit {
                    33.
                } else {
                    27.
                }) * scale;
            let size = map.style.font_scale
                * if small {
                    15.5
                } else if lit {
                    22.
                } else {
                    19.
                }
                * scale;
            let mut label = centered(mx, ty, width + 14. * scale, 42. * scale);
            if !row.answers.is_empty() {
                let ix = mx
                    - ((title.chars().count() as f32 * size * 0.54).min(width / 2. - 16. * scale)
                        + 6. * scale);
                f.icon(
                    centered(ix, ty, 20. * scale, 20. * scale),
                    UiIcon::Fork,
                    color(map.style.accent, 1.),
                );
                label[0] += 26. * scale;
                label[2] -= 26. * scale;
            }
            caption(
                f,
                &format!("book.map.scene.{i}"),
                title,
                label,
                size,
                0.07,
                if lit { map.style.focus } else { map.style.text },
            );
            hit(&mut self.buttons, area, Control::Pick(i, None));
        }
        map.footer(f, &l, &mut self.buttons, self.cursor);
    }
}
