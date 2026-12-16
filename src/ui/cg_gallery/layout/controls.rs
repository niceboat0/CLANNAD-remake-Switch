//! Local controls for the scene directory and the current picture.
use super::*;

fn centered(f: &mut Frame, id: &str, value: &str, rect: Rect, size: f32, ink: [u8; 3]) {
    word(f, id, value, rect, size, ink);
    f.text.last_mut().unwrap().style.centered = true;
}

impl Picker {
    fn label(self, second: bool) -> &'static str {
        match (self, second) {
            (Self::Scope, false) => "已解锁",
            (Self::Scope, true) => "全部场景",
            (Self::Version, false) => "重绘",
            (Self::Version, true) => "原版",
        }
    }
    fn selected(self, s: &State) -> bool {
        match self {
            Self::Scope => s.show_locked,
            Self::Version => s.original,
        }
    }
    fn bounds(self, s: &State, f: &Frame) -> Rect {
        match self {
            Self::Scope => [132., 61., 125., 42.],
            Self::Version if s.full => [1016., 658., 88., 44.],
            Self::Version => {
                let units: f32 = s
                    .current()
                    .section
                    .chars()
                    .map(|c| if c.is_ascii() { 0.6 } else { 1. })
                    .sum();
                let x = 324.
                    + (units * 15. * f.fonts.size_scale(FontTarget::Ui).clamp(0.9, 1.2)).min(104.);
                [x, 658., 79., 39.]
            }
        }
    }
}
impl State {
    pub(super) fn controls(
        &self,
        f: &mut Frame,
        buttons: &mut Vec<Button>,
        p: &Palette,
        mouse: (f32, f32),
    ) {
        if self.clean {
            return;
        }
        for kind in [Picker::Scope, Picker::Version] {
            if self.full && kind == Picker::Scope {
                continue;
            }
            let rect = kind.bounds(self, f);
            let [x, y, w, h] = rect;
            let mid = y + h / 2.;
            let open = self.picker.is_some_and(|(k, _)| k == kind);
            let focus = open || contains(rect, mouse);
            let ink = if focus { p.accent } else { p.soft };
            let scope = kind == Picker::Scope;
            if !scope {
                let divider = if self.full { x + w + 6. } else { x };
                f.rect([divider, mid - 9., 1., 18.], p.rule());
            }
            let id = if scope {
                "album.scope"
            } else {
                "album.original"
            };
            let label = kind.label(kind.selected(self));
            let size = 15. * f.fonts.size_scale(FontTarget::Ui).min(1.4);
            word(
                f,
                id,
                label,
                [x + 5., mid - size * 0.75, w - 30., 32.],
                15.,
                ink,
            );
            f.text.last_mut().unwrap().style.right_aligned = true;
            let cx = x + w - 13.;
            f.icon(
                [cx - 10., mid - 10., 20., 20.],
                crate::render::UiIcon::ChevronDown,
                color(ink, 1.),
            );
            if open == scope {
                let q = f.quads.last_mut().unwrap();
                q.rotation = std::f32::consts::PI;
                q.pivot = [cx, mid];
            }
            if focus {
                let width = label.chars().count() as f32 * size + 18.;
                f.rect(
                    [x + w - 7. - width, y + h - 3., width, 1.],
                    color(ink, 0.55),
                );
            }
            hot(buttons, rect, Control::Open(kind));
        }
        let Some((kind, highlight)) = self.picker else {
            return;
        };
        let [x, y, w, h] = kind.bounds(self, f);
        let width = if kind == Picker::Scope { 139. } else { 110. };
        let left = if kind == Picker::Scope {
            x + w - width
        } else {
            x
        };
        let top = if kind == Picker::Scope {
            y + h + 2.
        } else {
            y - 94.
        };
        f.begin_overlay();
        // Consume the outside click so it cannot select a scene underneath.
        hot(buttons, SCREEN, Control::Dismiss);
        f.rect([left - 2., top + 2., width + 4., 95.], [0., 0., 0., 0.09]);
        f.rect([left - 1., top - 1., width + 2., 94.], color(p.soft, 0.3));
        f.rect([left, top, width, 92.], color(p.paper, 1.));
        for (i, second) in [false, true].into_iter().enumerate() {
            let row = [left + 4., top + 4. + 42. * i as f32, width - 8., 42.];
            let active = kind.selected(self) == second;
            if contains(row, mouse)
                || (highlight == second && !contains([left, top, width, 92.], mouse))
            {
                f.rect(row, color(p.accent, 0.11));
            }
            word(
                f,
                if second {
                    "album.option.second"
                } else {
                    "album.option.first"
                },
                kind.label(second),
                [left + 14., row[1] + 7., width - 41., 33.],
                16.,
                if active { p.accent } else { p.ink },
            );
            if active {
                let (x, y) = (left + width - 21., row[1] + 21.);
                line(f, [x - 5., y], [x - 1., y + 4.], color(p.accent, 1.));
                line(f, [x - 1., y + 4.], [x + 6., y - 5.], color(p.accent, 1.));
            }
            hot(buttons, row, Control::Choose(kind, second));
        }
    }

    pub(super) fn empty(&self, f: &mut Frame, buttons: &mut Vec<Button>, mouse: (f32, f32)) {
        f.image(SCREEN, crate::render::TITLE_BACKGROUND_TEXTURE, 1.);
        f.glow([342., 14., 980., 648.], color([255, 255, 247], 0.64), false);
        for i in 0..12 {
            let n = i as f32;
            let t = self.clock as f32 / 1000.;
            let x = (47. + 317. * n + 18. * (0.15 * t + 2.4 * n).sin()).rem_euclid(1270.);
            let y = (750. + 137. * n - t * (4. + (i % 4) as f32)).rem_euclid(765.) - 21.;
            let r = 6. + (i % 5) as f32 * 2.;
            f.glow(
                [x - r, y - r, r * 2., r * 2.],
                color([255, 251, 202], 0.86),
                false,
            );
        }
        let cx = 832.;
        let line_color = color([94, 140, 125], 0.58);
        let clear = color([94, 140, 125], 0.);
        f.horizontal_gradient([cx - 180., 323., 160., 1.], clear, line_color);
        f.horizontal_gradient([cx + 20., 323., 160., 1.], line_color, clear);
        f.rect([cx - 5., 318., 10., 10.], line_color);
        let q = f.quads.last_mut().unwrap();
        q.pivot = [cx, 323.];
        q.rotation = std::f32::consts::FRAC_PI_4;
        f.rect([cx - 4., 319., 8., 8.], color([255, 255, 249], 1.));
        let q = f.quads.last_mut().unwrap();
        q.pivot = [cx, 323.];
        q.rotation = std::f32::consts::FRAC_PI_4;
        centered(
            f,
            "album.empty",
            "目前还没有解锁任何 CG。",
            [cx - 265., 264., 530., 51.],
            23.,
            [35, 63, 57],
        );
        let button = [cx - 121., 341., 242., 54.];
        let hover = contains(button, mouse);
        let ink = if hover { [17, 71, 53] } else { [40, 84, 70] };
        if hover {
            let tint = color([219, 242, 224], 0.65);
            f.horizontal_gradient([cx - 120., 341., 120., 54.], clear, tint);
            f.horizontal_gradient([cx, 341., 120., 54.], tint, clear);
        }
        centered(
            f,
            "album.browse",
            "查看全部 CG",
            [cx - 105., 351., 210., 44.],
            21.,
            ink,
        );
        for dir in [-1., 1.] {
            let x = cx + dir * if hover { 99. } else { 104. };
            line(f, [x + dir * 5., 363.], [x, 368.], color(ink, 1.));
            line(f, [x, 368.], [x + dir * 5., 373.], color(ink, 1.));
        }
        hot(buttons, button, Control::Choose(Picker::Scope, true));
        centered(
            f,
            "album.spoilers",
            "含未解锁的剧情画面",
            [cx - 200., 395., 400., 36.],
            15.,
            [73, 93, 84],
        );
    }
}
