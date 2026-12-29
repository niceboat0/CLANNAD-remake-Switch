//! In-game expansion menu and the player's own reading history. No CLANNAD
//! route map or opening checkpoints are used here.
mod cover;
mod map;
use super::extras::SERIF;
use super::*;
pub(super) use map::Control;
use winit::keyboard::{Key, NamedKey};

#[derive(Default)]
pub(super) struct State {
    pub linked: bool,
    pub(super) presentation: crate::expansion_ui::Presentation,
    pub unlock_notice: bool,
    pub school_roll_viewed: bool,
    cover: cover::Title,
    pub(super) map: map::Map,
    pub image: Option<usize>,
    images: Vec<usize>,
    sheet: usize,
    seen: std::collections::BTreeSet<String>,
}

impl State {
    pub fn page(&mut self, delta: i32) {
        if let Some(i) = self.image {
            self.image = Some(
                i.saturating_add_signed(delta as isize)
                    .min(self.images.len().saturating_sub(1)),
            );
        } else {
            self.sheet = self
                .sheet
                .saturating_add_signed(delta as isize)
                .min(self.images.len().saturating_sub(1) / self.presentation.gallery.page_size());
        }
    }
}

impl Ui {
    pub fn initialize_book(&mut self, presentation: crate::expansion_ui::Presentation) {
        self.book.presentation = presentation;
        self.open_book();
    }

    pub(super) fn open_book(&mut self) {
        if !self.book.linked {
            self.book.seen = crate::settings::read_json(&self.save_dir.join("gallery.json"))
                .ok()
                .flatten()
                .unwrap_or_default();
        }
        self.book.linked = true;
        self.prepare_book_title();
        self.title.finish();
    }

    pub(super) fn book_pointer(&mut self, p: (f32, f32)) {
        if self.book.linked && self.view == View::Title {
            self.book.cover.point(p, &self.book.presentation.title);
        } else if self.view == View::BookTimeline {
            self.book.map.motion(p);
        }
    }

    pub(super) fn book_key(&mut self, key: &Key) -> Option<Signal> {
        use NamedKey::*;
        if self.view == View::BookTimeline {
            return self.book_map_key(key);
        }
        let Key::Named(k) = key else {
            return None;
        };
        if self.view == View::Title {
            return self.book_title_key(*k);
        } else if self.view == View::BookGallery {
            match k {
                Escape => return Some(self.perform(Action::Back)),
                ArrowLeft | PageUp => self.book.page(-1),
                ArrowRight | PageDown => self.book.page(1),
                Enter | Space if !self.book.images.is_empty() => {
                    self.book.image =
                        Some(self.book.sheet * self.book.presentation.gallery.page_size())
                }
                _ => return None,
            }
        }
        Some(Signal::None)
    }

    pub(super) fn draw_book(&mut self, f: &mut Frame) {
        f.book_atlas = Some(self.book.presentation.atlas.clone());
        match self.view {
            View::BookTimeline => self.draw_book_timeline(f),
            View::BookGallery => {
                self.draw_title_background(f);
                self.draw_book_gallery(f);
            }
            _ => self.draw_book_title(f),
        }
    }
}

impl Ui {
    pub(super) fn book_seen(&mut self, frame: &Frame) {
        let Some(content) = clannad_remake::content::active() else {
            return;
        };
        let mut changed = false;
        for quad in &frame.quads {
            if quad.tint[3] <= 0.001 {
                continue;
            }
            let Some(i) = quad.texture.checked_sub(content.art[0].texture) else {
                continue;
            };
            if let Some(art) = content.art.get(i)
                && art
                    .resource
                    .strip_prefix("CG")
                    .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
                && !self.book.seen.contains(art.resource)
            {
                changed |= self.book.seen.insert(art.resource.to_string());
            }
        }
        if changed
            && let Err(e) =
                crate::settings::write_json(&self.save_dir.join("gallery.json"), &self.book.seen)
        {
            self.notify(format!("无法记录 CG：{e}"));
        }
    }
    pub(super) fn open_book_gallery(&mut self) {
        let Some(content) = clannad_remake::content::active() else {
            return;
        };
        self.book.image = None;
        self.book.sheet = 0;
        self.book.images = content
            .art
            .iter()
            .enumerate()
            .filter(|(_, a)| self.book.seen.contains(a.resource))
            .map(|(i, _)| i)
            .collect();
        let order = &self.book.presentation.gallery.order;
        if !order.is_empty() {
            self.book.images.sort_by_cached_key(|&i| {
                order
                    .iter()
                    .position(|id| id == content.art[i].resource)
                    .unwrap_or(usize::MAX)
            });
        }
    }
    fn draw_book_gallery(&mut self, f: &mut Frame) {
        let Some(content) = clannad_remake::content::active() else {
            return;
        };
        let b = &self.book;
        let gallery = &b.presentation.gallery;
        let count = gallery.page_size();
        if let Some(i) = b.image.and_then(|i| b.images.get(i)) {
            let a = &content.art[*i];
            f.rect([0., 0., 1280., 720.], [0., 0., 0., 1.]);
            f.image(a.sprite_rect, a.texture, 1.);
            self.buttons.push(Button {
                rect: [0., 0., 1280., 720.],
                action: Action::BookImage(None),
            });
            return;
        }
        f.rect([0., 0., 1280., 720.], [0.04, 0.12, 0.10, 0.46]);
        f.rect(
            [75., 32., 1130., 656.],
            gallery.panel.map(|c| c as f32 / 255.),
        );
        f.text(
            "book.gallery",
            gallery.heading.as_str(),
            [123., 51., 670., 64.],
            31.,
            gallery.ink,
        );
        f.text(
            "book.back",
            "←　返回",
            [1050., 58., 118., 42.],
            21.,
            gallery.ink,
        );
        self.buttons.push(Button {
            rect: [1040., 42., 130., 65.],
            action: Action::Back,
        });
        if b.images.is_empty() {
            f.text(
                "book.empty",
                gallery.empty.as_str(),
                [470., 332., 550., 50.],
                24.,
                MUTED,
            );
            return;
        }
        let step_x = 975. / gallery.columns as f32;
        let step_y = 522. / gallery.rows as f32;
        let width = (step_x - 29.).min((step_y - 7.5) * 16. / 9.);
        let height = width * 9. / 16.;
        for (i, &index) in b
            .images
            .iter()
            .enumerate()
            .skip(b.sheet * count)
            .take(count)
        {
            let rect = cover::centered(
                145.5 + (i % gallery.columns) as f32 * step_x + step_x / 2.,
                107.25 + ((i % count) / gallery.columns) as f32 * step_y + step_y / 2.,
                width,
                height,
            );
            f.image(rect, content.art[index].texture, 1.);
            f.quads.last_mut().unwrap().thumbnail = true;
            self.buttons.push(Button {
                rect,
                action: Action::BookImage(Some(i)),
            });
        }
        f.text(
            "book.pg",
            format!("{}/{}", b.sheet + 1, b.images.len().div_ceil(count)),
            [613., 638., 120., 38.],
            19.,
            gallery.ink,
        );
        for (delta, x, label, enabled) in [
            (-1, 155., "上一页", b.sheet > 0),
            (1, 1026., "下一页", (b.sheet + 1) * count < b.images.len()),
        ] {
            if enabled {
                f.text(
                    format!("book.page{delta}"),
                    label,
                    [x, 638., 115., 41.],
                    19.,
                    gallery.ink,
                );
                self.buttons.push(Button {
                    rect: [x, 628., 115., 54.],
                    action: Action::BookPage(delta),
                });
            }
        }
    }
}
