//! One full-length recording per entry, in the order of the original music room.
use super::extras::{GREEN, MUTED_GREEN, ROMAN, SERIF, cover, label, smooth};
use super::settings_design::{color, line, rounded_all_corners};
use super::*;
use serde::Deserialize;
use std::{collections::BTreeSet, path::Path, sync::LazyLock};
use winit::keyboard::{Key, NamedKey};

#[derive(Deserialize)]
struct TrackData<'a> {
    title: &'a str,
    theme: &'a str,
    cover: &'a str,
    duration_ms: u64,
}
type Track = TrackData<'static>;

pub(super) fn validate_catalog(data: &[u8]) -> anyhow::Result<()> {
    let tracks: Vec<TrackData<'_>> = serde_json::from_slice(data)?;
    anyhow::ensure!(
        !tracks.is_empty()
            && tracks
                .iter()
                .all(|t| !t.theme.is_empty() && t.duration_ms != 0),
        "音乐目录为空或曲目信息无效"
    );
    Ok(())
}
static TRACKS: clannad_remake::overlay::Reloadable<Vec<Track>> =
    clannad_remake::overlay::Reloadable::new(|| {
        let raw = clannad_remake::overlay::static_json_or(
            &clannad_update::WorkId::Main,
            "assets/audio/music-room.json",
            include_str!("../../assets/audio/music-room.json"),
        );
        serde_json::from_str(raw).unwrap_or_else(|_| {
            serde_json::from_str(include_str!("../../assets/audio/music-room.json"))
                .expect("embedded music catalog")
        })
    });
fn tracks() -> &'static [Track] {
    static AFTER: LazyLock<Vec<Track>>=LazyLock::new(|| {
        crate::audio::music::book_tracks().iter().map(|s| Track{
            title:&s.resource,theme:&s.theme,cover:"BG005Y",
            duration_ms:(s.end_frame as u64)*1000/(s.sample_rate.max(1) as u64),
        }).collect()
    });
    if clannad_remake::content::active().is_some(){ &AFTER } else { TRACKS.get() }
}
const VISIBLE: usize = 9;

/// First covers in catalog order, for title-screen idle precache.
/// The sleeve displays at 293px, so the 512 tier is the real
/// request tier; precaching at 1024 quadrupled resident bytes.
pub(super) fn precache_covers(f: &mut Frame) {
    for track in tracks().iter().take(16) {
        if let Some(art) = clannad_remake::assets::art(track.cover) {
            let key = crate::render::ArtKey::Bundled(art.texture);
            if !f.precache.iter().any(|entry| entry.0 == key) {
                f.precache.push((key, 512));
            }
        }
    }
}
const SEEK: Rect = [150., 543., 418., 24.];
const VOLUME: Rect = [532., 598., 76., 24.];
const SCROLL: Rect = [1178., 211., 20., 423.];
const LIST: Rect = [680., 211., 520., 423.];
const CREAM: [u8; 3] = [237, 242, 221];
const SOFT: [u8; 3] = [194, 211, 194];

#[derive(Clone, Debug)]
pub enum Control {
    Track(usize),
    Toggle,
    Step(isize),
    Heard(bool),
    Mute,
}
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Seek,
    Volume,
    Scroll,
}

pub(super) struct State {
    heard: BTreeSet<String>,
    only_heard: bool,
    current: usize,
    previous: usize,
    change_ms: u64,
    pos: u64,
    playing: bool,
    started: bool,
    offset: usize,
    spin: f32,
    volume: f32,
    muted: bool,
    drag: Option<Drag>,
}
impl State {
    pub(super) fn load(dir: &Path) -> Self {
        let heard = crate::settings::read_json(&dir.join("heard-music.json"))
            .unwrap_or_else(|e| {
                eprintln!("无法读取音乐鉴赏记录：{e}");
                None
            })
            .unwrap_or_default();
        Self {
            heard,
            only_heard: false,
            current: 0,
            previous: 0,
            change_ms: 700,
            pos: 0,
            playing: false,
            started: false,
            offset: 0,
            spin: 0.,
            volume: 0.65,
            muted: false,
            drag: None,
        }
    }
    fn visible_tracks(&self) -> Vec<usize> {
        (0..tracks().len())
            .filter(|i| !self.only_heard || self.heard.contains(tracks()[*i].theme))
            .collect()
    }
    fn reveal(&mut self) {
        let items = self.visible_tracks();
        if let Some(pos) = items.iter().position(|i| *i == self.current) {
            self.offset = self.offset.clamp(pos.saturating_sub(VISIBLE - 1), pos);
        }
        self.offset = self.offset.min(items.len().saturating_sub(VISIBLE));
    }
}
fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

impl Ui {
    pub(super) fn enter_music_room(&mut self) {
        self.audio.suspend_title();
        let s = &mut self.music_room;
        s.drag = None;
        s.pos = 0;
        s.started = false;
        s.playing = false;
        s.only_heard = false;
        s.reveal();
        self.audio.album_volume(if s.muted { 0. } else { s.volume });
    }
    pub(super) fn leave_music_room(&mut self) {
        self.music_room.drag = None;
        self.audio.leave_album();
    }
    pub(super) fn heard_music(&mut self, theme: &str) {
        let theme = if theme == clannad_remake::movies::TV_ENDING {
            "BGM34"
        } else {
            theme
        };
        if tracks().iter().any(|t| t.theme == theme)
            && self.music_room.heard.insert(theme.into())
            && let Err(e) = crate::settings::write_json(
                &self.save_dir.join("heard-music.json"),
                &self.music_room.heard,
            )
        {
            eprintln!("无法保存音乐鉴赏记录：{e}");
        }
    }
    fn start_track(&mut self, index: usize) {
        let s = &mut self.music_room;
        if s.current != index {
            if s.change_ms >= 350 {
                s.previous = s.current;
            }
            s.current = index;
            s.change_ms = 0;
            s.pos = 0;
        }
        s.drag = None;
        s.reveal();
        match self.audio.album_start(tracks()[index].theme, s.pos) {
            Ok(()) => {
                s.playing = true;
                s.started = true;
                self.heard_music(tracks()[index].theme);
            }
            Err(e) => {
                s.playing = false;
                s.started = false;
                self.notify(format!("无法播放《{}》：{e}", tracks()[index].title));
            }
        }
    }
    pub(super) fn music_control(&mut self, control: Control) {
        if self.view != View::MusicRoom {
            return;
        }
        let s = &mut self.music_room;
        match control {
            Control::Track(i) if i == s.current => self.music_control(Control::Toggle),
            Control::Track(i) if i < tracks().len() => self.start_track(i),
            Control::Track(_) => {}
            Control::Toggle => {
                if s.started {
                    self.audio.album_toggle();
                    s.playing = !s.playing;
                } else {
                    let i = s.current;
                    self.start_track(i);
                }
            }
            Control::Step(d) => {
                let items = s.visible_tracks();
                if items.is_empty() {
                    return;
                }
                let pos = items.iter().position(|i| *i == s.current);
                let next = pos.map_or(if d > 0 { 0 } else { items.len() - 1 }, |p| {
                    (p as isize + d).rem_euclid(items.len() as isize) as usize
                });
                s.pos = 0;
                self.start_track(items[next]);
            }
            Control::Heard(only) => {
                s.only_heard = only;
                s.offset = 0;
                s.reveal();
            }
            Control::Mute => {
                if s.volume == 0. {
                    s.volume = 0.65;
                    s.muted = false;
                } else {
                    s.muted = !s.muted;
                }
                self.audio.album_volume(if s.muted { 0. } else { s.volume });
            }
        }
    }
    pub(super) fn scroll_music(&mut self, delta: isize) {
        let s = &mut self.music_room;
        s.offset = s
            .offset
            .saturating_add_signed(delta)
            .min(s.visible_tracks().len().saturating_sub(VISIBLE));
    }
    pub(super) fn music_key(&mut self, key: &Key) -> Option<Signal> {
        let control = match key {
            Key::Named(NamedKey::Space | NamedKey::Enter) => Control::Toggle,
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowRight) => Control::Step(1),
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowLeft) => Control::Step(-1),
            Key::Named(NamedKey::PageUp | NamedKey::PageDown) => {
                self.scroll_music(if matches!(key, Key::Named(NamedKey::PageUp)) {
                    -(VISIBLE as isize)
                } else {
                    VISIBLE as isize
                });
                return Some(Signal::None);
            }
            _ => return None,
        };
        Some(self.perform(Action::Music(control)))
    }
    pub(super) fn start_music_drag(&mut self) -> bool {
        if self.view != View::MusicRoom {
            return false;
        }
        self.music_room.drag = [
            (SEEK, Drag::Seek),
            (VOLUME, Drag::Volume),
            (SCROLL, Drag::Scroll),
        ]
        .into_iter()
        .find(|(r, _)| contains(*r, self.cursor))
        .map(|(_, d)| d);
        self.music_drag(self.cursor);
        self.music_room.drag.is_some()
    }
    pub(super) fn music_drag(&mut self, p: (f32, f32)) {
        let s = &mut self.music_room;
        if p == (-1., -1.) {
            return;
        }
        let fraction = |r: Rect| ((p.0 - r[0]) / r[2]).clamp(0., 1.);
        match s.drag {
            Some(Drag::Seek) => {
                s.pos = (fraction(SEEK) * tracks()[s.current].duration_ms.saturating_sub(1) as f32)
                    as u64
            }
            Some(Drag::Volume) => {
                s.volume = fraction(VOLUME);
                s.muted = false;
                self.audio.album_volume(s.volume);
            }
            Some(Drag::Scroll) => {
                let max = s.visible_tracks().len().saturating_sub(VISIBLE);
                s.offset =
                    (((p.1 - SCROLL[1]) / SCROLL[3]).clamp(0., 1.) * max as f32).round() as usize;
            }
            None => {}
        }
    }
    pub(super) fn end_music_drag(&mut self) -> bool {
        let drag = self.music_room.drag.take();
        if drag == Some(Drag::Seek)
            && let Err(e) = self.audio.album_seek(self.music_room.pos)
        {
            self.notify(format!("无法定位曲目：{e}"));
        }
        drag.is_some()
    }
    pub(super) fn tick_music_room(&mut self, delta: u64) {
        if let Some((theme, error)) = self.audio.take_album_error() {
            // Only the current track's failure is reported; a stale
            // error must not stop or blame the track now selected. A
            // failed switch stops the previous track, so the room falls
            // back to "not playing" on the track it shows.
            if theme == tracks()[self.music_room.current].theme {
                if !self.audio.album_status().is_some_and(|(t, ..)| t == theme) {
                    self.music_room.playing = false;
                    self.music_room.started = false;
                }
                let title = tracks()[self.music_room.current].title;
                self.notify(format!("无法播放《{title}》：{error}"));
            }
        }
        let s = &mut self.music_room;
        s.change_ms = if self.settings.no_window_animation {
            700
        } else {
            (s.change_ms + delta).min(700)
        };
        let shown = tracks()[s.current].theme;
        // Status of another track (one still stopping after a switch)
        // must not drive the progress, play state or auto-advance of the
        // track shown here.
        if let Some((_, pos, playing, ended)) = self
            .audio
            .album_status()
            .filter(|(theme, ..)| *theme == shown)
        {
            if s.drag != Some(Drag::Seek) {
                s.pos = pos.min(tracks()[s.current].duration_ms);
            }
            s.playing = playing;
            if playing && !self.settings.no_window_animation {
                s.spin = (s.spin + delta as f32 / 15000. * std::f32::consts::TAU)
                    % std::f32::consts::TAU;
            }
            if ended {
                self.music_control(Control::Step(1));
            }
        }
    }
    pub(super) fn draw_music_room(&mut self, f: &mut Frame) {
        let s = &self.music_room;
        let current = &tracks()[s.current];
        let old = &tracks()[s.previous];
        let blend = smooth(s.change_ms as f32 / 700.);
        let style = &self.book.presentation.music;
        let background = if self.book.linked {
            style
                .background
                .as_deref()
                .unwrap_or(&self.book.presentation.title.background)
        } else {
            "grove"
        };
        let title = |track: &Track| {
            if self.book.linked {
                style
                    .names
                    .get(track.theme)
                    .map_or(track.title, String::as_str)
            } else {
                track.title
            }
        };
        let sleeve_art = |track: &Track| {
            if self.book.linked {
                style
                    .covers
                    .get(track.theme)
                    .map_or(background, String::as_str)
            } else {
                track.cover
            }
        };
        cover(f, background, [0., 0., 1280., 720.], 0.5, 1.);
        f.rect([0., 0., 1280., 720.], color([233, 240, 225], 0.9));
        let heading = if self.book.linked {
            style.heading.as_deref().unwrap_or("音乐鉴赏室")
        } else {
            "音乐鉴赏室"
        };
        // Only expansion headers can carry long authored titles. Keep the main
        // story's header geometry untouched and fit the expansion title here.
        let (heading_width, heading_size, english_x) = if self.book.linked {
            const WIDTH: f32 = 400.;
            let units: f32 = heading
                .chars()
                .map(|c| {
                    if c.is_whitespace() {
                        0.3
                    } else if c.is_ascii() {
                        0.75
                    } else {
                        1.0
                    }
                })
                .sum();
            let size = 34.0f32.min(WIDTH / units.max(1.0));
            let x = (64. + units * size + 20.).clamp(267., 490.);
            (WIDTH, size, x)
        } else {
            (230., 34., 267.)
        };
        label(
            f,
            "album.header",
            heading,
            [64., 29., heading_width, 61.],
            heading_size,
            SERIF,
            GREEN,
            1.,
        );
        label(
            f,
            "album.en",
            "Music Room",
            [english_x, 39., 245., 51.],
            32.,
            ROMAN,
            MUTED_GREEN,
            1.,
        );
        label(
            f,
            "album.back",
            "←  返回特别收录",
            [1080., 43., 174., 42.],
            16.,
            SERIF,
            MUTED_GREEN,
            1.,
        );
        self.buttons.push(Button {
            rect: [1065., 29., 162., 52.],
            action: Action::Back,
        });
        cover(f, background, [62., 96., 593., 561.], 0.45, 1.);
        f.vertical_gradient(
            [62., 96., 593., 561.],
            color([35, 68, 60], 0.78),
            color([24, 51, 47], 1.),
        );
        f.horizontal_gradient(
            [655., 96., 562., 561.],
            color([237, 241, 229], 1.),
            color([250, 250, 240], 1.),
        );
        f.rect([285., 146., 286., 286.], color(CREAM, 1.));
        let disc = f.quads.last_mut().unwrap();
        disc.shape = 18.;
        disc.rounding[0] = s.spin;
        let start = f.quads.len();
        let sleeve = [134., 134., 293., 293.];
        f.rect([137., 139., 295., 295.], color([12, 36, 31], 0.45));
        // Prefetch the neighbouring covers at the small tier so
        // stepping / auto-advance does not cold-decode each sleeve.
        {
            let items = s.visible_tracks();
            if let Some(pos) = items.iter().position(|i| *i == s.current) {
                for delta in [1isize, -1] {
                    let next =
                        items[(pos as isize + delta).rem_euclid(items.len() as isize) as usize];
                    if let Some(art) = clannad_remake::assets::art(sleeve_art(&tracks()[next])) {
                        let key = crate::render::ArtKey::Bundled(art.texture);
                        if !f.upcoming_small.iter().any(|entry| entry.0 == key) {
                            f.upcoming_small.push((key, 512));
                        }
                    }
                }
                // A track plays for minutes: idle-precache farther
                // covers so manual skipping / auto-advance hits.
                for delta in [2isize, -2, 3, -3, 4, -4, 5, -5] {
                    let next =
                        items[(pos as isize + delta).rem_euclid(items.len() as isize) as usize];
                    if let Some(art) = clannad_remake::assets::art(sleeve_art(&tracks()[next])) {
                        let key = crate::render::ArtKey::Bundled(art.texture);
                        if !f.precache.iter().any(|entry| entry.0 == key) {
                            f.precache.push((key, 512));
                        }
                    }
                }
            }
        }
        // The outgoing cover stays underneath until the incoming one
        // has actually decoded: removing it at blend end left a blank
        // sleeve whenever the cold decode outlasted the 700 ms blend.
        if s.previous != s.current {
            cover(f, sleeve_art(old), sleeve, 0.5, 1.);
            if let Some(quad) = f.quads.last_mut() {
                quad.decode_priority = -1;
            }
        }
        cover(f, sleeve_art(current), sleeve, 0.5, blend.max(0.01));
        if let Some(quad) = f.quads.last_mut() {
            quad.decode_priority = 1;
        }
        f.vertical_gradient(
            [134., 250., 293., 177.],
            color([17, 40, 36], 0.),
            color([17, 40, 36], 0.89),
        );
        rounded_all_corners(f, [139., 139., 283., 283.], color(CREAM, 0.55), 1., 1.);
        if self.book.linked {
            label(
                f,
                "work_album",
                &self.book.presentation.bridge.title[0],
                [163., 331., 239., 58.],
                33.,
                SERIF,
                CREAM,
                1.,
            );
        } else {
            f.image(
                [160., 340., 219., 50.],
                crate::render::TITLE_WORDMARK_TEXTURE,
                1.,
            );
            let logo = f.quads.last_mut().unwrap();
            logo.overlay_tint = color(CREAM, 1.);
            logo.bottom_overlay_tint = logo.overlay_tint;
        }
        for q in &mut f.quads[start..] {
            q.rotation = -3_f32.to_radians();
            q.pivot = [280., 280.];
        }
        label(
            f,
            "album.print",
            "Original Soundtrack",
            [163., 388., 238., 34.],
            20.,
            ROMAN,
            CREAM,
            1.,
        );
        label(
            f,
            "album.number",
            &format!("Track {:02} / {}", s.current + 1, tracks().len()),
            [111., 450., 275., 40.],
            20.,
            ROMAN,
            SOFT,
            1.,
        );
        let status = if s.playing {
            "播放中"
        } else if s.started {
            "已暂停"
        } else {
            "待播放"
        };
        label(
            f,
            "album.status",
            status,
            [534., 455., 80., 34.],
            15.,
            SERIF,
            SOFT,
            1.,
        );
        let fade = smooth(s.change_ms as f32 / 210.);
        for (id, track, alpha, y) in [
            ("album.old", old, 1. - fade, 482. - 8. * fade),
            ("album.now", current, fade, 482. + 8. * (1. - fade)),
        ] {
            if alpha > 0. {
                let size = if title(track).chars().count() > 16 {
                    24.
                } else if title(track).chars().count() > 9 {
                    28.
                } else {
                    36.
                };
                label(
                    f,
                    id,
                    title(track),
                    [110., y, 510., 62.],
                    size,
                    SERIF,
                    CREAM,
                    alpha,
                );
            }
        }
        label(
            f,
            "album.elapsed",
            &clock(s.pos),
            [105., 544., 50., 26.],
            14.,
            ROMAN,
            SOFT,
            1.,
        );
        label(
            f,
            "album.duration",
            &clock(current.duration_ms),
            [579., 544., 53., 26.],
            14.,
            ROMAN,
            SOFT,
            1.,
        );
        slider(f, SEEK, s.pos as f32 / current.duration_ms as f32);
        let volume = if s.muted { 0. } else { s.volume };
        slider(f, VOLUME, volume);
        let play_rect = [160., 582., 52., 52.];
        rounded_all_corners(f, play_rect, color(CREAM, 1.), 26., 0.);
        transport(
            f,
            186.,
            608.,
            if s.playing {
                Transport::Pause
            } else {
                Transport::Play
            },
            GREEN,
        );
        transport(f, 126., 608., Transport::Previous, CREAM);
        transport(f, 247., 608., Transport::Next, CREAM);
        label(
            f,
            "album.speaker",
            if volume == 0. { "静音" } else { "音量" },
            [476., 598., 56., 30.],
            15.,
            SERIF,
            CREAM,
            1.,
        );
        for (rect, c) in [
            (play_rect, Control::Toggle),
            ([101., 585., 46., 46.], Control::Step(-1)),
            ([223., 585., 48., 46.], Control::Step(1)),
            ([467., 584., 61., 49.], Control::Mute),
        ] {
            self.buttons.push(Button {
                rect,
                action: Action::Music(c),
            });
        }
        let items = s.visible_tracks();
        label(
            f,
            "album.catalog",
            "曲目目录",
            [687., 119., 265., 52.],
            27.,
            SERIF,
            GREEN,
            1.,
        );
        label(
            f,
            "album.count",
            &format!("{} 首", items.len()),
            [1137., 130., 65., 33.],
            15.,
            SERIF,
            MUTED_GREEN,
            1.,
        );
        for (i, (name, only)) in [
            ("全部曲目".to_owned(), false),
            (format!("已听 {}", s.heard.len()), true),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 687. + i as f32 * 93.;
            label(
                f,
                &format!("album.filter{i}"),
                &name,
                [x, 172., 93., 34.],
                15.,
                SERIF,
                GREEN,
                1.,
            );
            if only == s.only_heard {
                f.rect([x, 204., 65., 2.], color(GREEN, 0.8));
            }
            self.buttons.push(Button {
                rect: [x - 4., 166., 87., 40.],
                action: Action::Music(Control::Heard(only)),
            });
        }
        f.rect([687., 205., 498., 1.], color(MUTED_GREEN, 0.3));
        for (row, &i) in items.iter().skip(s.offset).take(VISIBLE).enumerate() {
            let y = LIST[1] + row as f32 * 47.;
            let rect = [687., y, 489., 47.];
            if i == s.current {
                f.rect(rect, color([219, 232, 213], 1.));
                f.rect([687., y, 3., 47.], color([88, 132, 104], 1.));
            } else if contains(rect, self.cursor) {
                f.rect(rect, color([230, 237, 223], 1.));
            }
            let number = if i == s.current && s.playing {
                // U+266B is missing from the console font; a filled dot marks playback.
                if cfg!(target_os = "horizon") {
                    "●".into()
                } else {
                    "♫".into()
                }
            } else {
                format!("{:02}", i + 1)
            };
            label(
                f,
                &format!("album.row.n{row}"),
                &number,
                [700., y + 13., 38., 35.],
                17.,
                ROMAN,
                MUTED_GREEN,
                1.,
            );
            let track = &tracks()[i];
            label(
                f,
                &format!("album.row.t{row}"),
                title(track),
                [742., y + 9., 378., 40.],
                if title(track).chars().count() > 19 {
                    16.
                } else {
                    18.
                },
                SERIF,
                GREEN,
                1.,
            );
            label(
                f,
                &format!("album.row.d{row}"),
                &clock(track.duration_ms),
                [1128., y + 14., 47., 31.],
                15.,
                ROMAN,
                MUTED_GREEN,
                1.,
            );
            f.rect([687., y + 46., 489., 1.], color(MUTED_GREEN, 0.16));
            self.buttons.push(Button {
                rect,
                action: Action::Music(Control::Track(i)),
            });
        }
        if items.is_empty() {
            label(
                f,
                "album.empty",
                "播放一首曲子后，就能在这里找到它。",
                [699., 239., 480., 45.],
                18.,
                SERIF,
                MUTED_GREEN,
                1.,
            );
        }
        if items.len() > VISIBLE {
            let h = SCROLL[3] * VISIBLE as f32 / items.len() as f32;
            let y = SCROLL[1] + (SCROLL[3] - h) * s.offset as f32 / (items.len() - VISIBLE) as f32;
            rounded_all_corners(f, [1183., y, 5., h], color([149, 171, 146], 1.), 2., 0.);
        }
    }
}
fn slider(f: &mut Frame, r: Rect, fraction: f32) {
    let width = r[2] * fraction.clamp(0., 1.);
    let y = r[1] + r[3] / 2.;
    f.rect([r[0], y - 1.5, r[2], 3.], color(SOFT, 0.35));
    f.rect([r[0], y - 1.5, width, 3.], color(CREAM, 1.));
    rounded_all_corners(
        f,
        [r[0] + width - 4., y - 4., 8., 8.],
        color(CREAM, 1.),
        4.,
        0.,
    );
}
#[derive(PartialEq)]
enum Transport {
    Play,
    Pause,
    Next,
    Previous,
}
fn transport(f: &mut Frame, x: f32, y: f32, kind: Transport, rgb: [u8; 3]) {
    let tint = color(rgb, 1.);
    if kind == Transport::Pause {
        for d in [-5., 2.] {
            f.rect([x + d, y - 8., 3., 16.], tint);
        }
    } else {
        let sign = if kind == Transport::Previous { -1. } else { 1. };
        for i in 0..12 {
            let h = 16. * (1. - i as f32 / 12.);
            f.rect([x + sign * (i as f32 - 5.), y - h / 2., 1.2, h], tint);
        }
        if kind != Transport::Play {
            line(f, [x + sign * 9., y - 8.], [x + sign * 9., y + 8.], tint);
        }
    }
}
