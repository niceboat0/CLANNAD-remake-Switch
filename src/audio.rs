use rodio::{Decoder, Player, Source};
#[cfg(not(target_os = "horizon"))]
use rodio::{DeviceSinkBuilder, MixerDeviceSink};
// The Switch: rodio has no output backend there; its mixer feeds audout (audio/horizon.rs).
#[cfg(target_os = "horizon")]
mod horizon;
use anyhow::Context;
#[cfg(target_os = "horizon")]
use horizon::HorizonOutput as MixerDeviceSink;
use std::{
    borrow::Cow,
    io::Cursor,
    sync::{Arc, mpsc},
};
mod decoder;
pub(crate) mod music;
pub(crate) mod original;
mod score;
use decoder::{decode_audio, decode_audio_unseekable};
mod settings;
pub(crate) mod setup;
pub(crate) mod sources;
use clannad_remake::movies::TV_ENDING;
use music::MusicSource;
pub use settings::{
    AudioBus, AudioSettings, VOICE_CHARACTERS, actor_group, cast, seed_voice_metadata, voice_actor,
    voice_preview_id,
};
pub(crate) use sources::take_failure as take_source_failure;
include!(concat!(env!("OUT_DIR"), "/voice_assets.rs"));

const PAUSE_MENU_MUSIC_GAIN: f32 = 0.60;
const PAUSE_MENU_FADE_MS: f32 = 250.;
const MUSIC_PREVIEW_FADE_MS: f32 = 200.;
const MUSIC_SWITCH_MS: f32 = 100.;
// While the next score is still decoding, the audible track sinks to this
// level over MUSIC_DUCK_MS instead of playing at full volume until the
// crossfade can start; the crossfade then runs from the ducked level.
const MUSIC_DUCK_MS: f32 = 250.;
const MUSIC_DUCK_GAIN: f32 = 0.12;
// decoded_music keeps the two most recent tracks so bouncing between two
// scenes does not re-decode, unless one track alone exceeds this size.
const MUSIC_CACHE_MAX_TRACK_BYTES: u64 = 40 * 1024 * 1024;
// Decoded BGM PCM the cache may retain, including room for the one upcoming score the
// loader prefetches (it waits in score::Loader's result channel, outside decoded_music).
const MUSIC_PCM_BUDGET: u64 = 64 << 20;

// Clamp to the target so interrupted fades reverse from their current level.
fn approach_gain(current: f32, target: f32, step: f32) -> f32 {
    target.clamp(current - step, current + step)
}

struct EffectTrack {
    channel: usize,
    resource: String,
    player: Option<Player>,
}
struct AmbientTrack {
    channel: usize,
    resource: String,
    started_ms: u64,
    gain: f32,
    player: Option<Player>,
}

/// A music-room track loading on a side thread: reading the NWA from
/// the SD card and seeking the decoder used to block the UI thread on
/// every track switch. The previous track keeps playing until this
/// one is ready to install.
struct AlbumPending {
    theme: &'static str,
    _live: Arc<()>,
    result: mpsc::Receiver<anyhow::Result<Decoder<Cursor<Cow<'static, [u8]>>>>>,
    paused: bool,
    seek_ms: Option<u64>,
}

struct AlbumJob {
    theme: &'static str,
    pos: u64,
    work: clannad_update::WorkId,
    live: std::sync::Weak<()>,
    result: mpsc::Sender<anyhow::Result<Decoder<Cursor<Cow<'static, [u8]>>>>>,
}

/// Load one album track. The byte path materialises the whole NWA as
/// WAV, so this must never run concurrently with itself: rapid track
/// switches used to spawn a thread per switch, each decoding a full
/// track to tens of MiB of WAV at once, and the current track then
/// failed under the memory/SD contention ("无法播放" after a few
/// switches). One worker, latest cue wins, superseded cues never start.
fn load_album_track(
    theme: &'static str,
    pos: u64,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<Decoder<Cursor<Cow<'static, [u8]>>>> {
    anyhow::ensure!(!cancelled(), "曲目已切换");
    let bytes = music_bytes(theme);
    anyhow::ensure!(!bytes.is_empty(), "Missing audio: music/{theme}");
    anyhow::ensure!(!cancelled(), "曲目已切换");
    let byte_len = bytes.len() as u64;
    let mut source = Decoder::builder()
        .with_data(Cursor::new(bytes))
        .with_byte_len(byte_len)
        .with_seekable(true)
        .build()?;
    if pos > 0 {
        source.try_seek(std::time::Duration::from_millis(pos))?;
    }
    Ok(source)
}

/// A settings preview (character voice and/or the audition music) loading
/// on a side thread, like AlbumPending: reading the clip from the SD card
/// and building its decoder used to block the UI on every tap. Dropping
/// this cancels the cue; the thread checks the live token between loads
/// and its results are discarded.
struct PreviewPending {
    _live: Arc<()>,
    result: mpsc::Receiver<PreviewLoad>,
    /// Loads still expected (voice and/or music) before this clears.
    remaining: usize,
    voice_pending: bool,
}

enum PreviewLoad {
    /// `None` when the clip has no bytes anywhere.
    Voice(Option<anyhow::Result<Decoder<Cursor<Cow<'static, [u8]>>>>>),
    Music(anyhow::Result<Decoder<Cursor<Cow<'static, [u8]>>>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewMix {
    Music,
    Voice,
    Both,
}

#[derive(Clone, Copy)]
pub enum MusicContext {
    Scene,
    Pause,
    Settings,
}

pub struct Audio {
    effects: Vec<EffectTrack>,
    ambient: Vec<AmbientTrack>,
    device: Option<MixerDeviceSink>,
    music: Option<Player>,
    // Only ordinary music can overlap. Movie clocks and scripted stops stay exact.
    outgoing: Option<(Player, f32)>,
    switch_gain: f32,
    /// Audible-track level while the next score decodes: 1 sinking to
    /// MUSIC_DUCK_GAIN, folded into the outgoing gain at the handoff.
    pending_duck: f32,
    score_loader: score::Loader,
    /// Most recent decoded tracks, newest last (see cache_music).
    decoded_music: Vec<(&'static str, MusicSource)>,
    voice: Option<Player>,
    nature: Option<Player>,
    nature_enabled: bool,
    theme: &'static str,
    music_gain: f32,
    voice_id: Option<String>,
    voice_offset_ms: u128,
    preview: Option<Player>,
    preview_id: Option<String>,
    preview_music: Option<Player>,
    preview_pending: Option<PreviewPending>,
    album: Option<(&'static str, Player)>,
    album_pending: Option<AlbumPending>,
    album_worker: Option<mpsc::Sender<AlbumJob>>,
    /// Audible album level while the next track loads (see pending_duck).
    album_duck: f32,
    album_error: Option<(&'static str, String)>,
    album_gain: f32,
    preview_mix: Option<PreviewMix>,
    title_select: Option<Player>,
    choice_hover: Option<Player>,
    hover_asset: &'static str,
    settings: AudioSettings,
    focused: bool,
    duck_gain: f32,
    preview_duck_gain: f32,
    menu_music_gain: f32,
    settings_blend: f32,
    music_preview_blend: f32,
}

pub(crate) struct TrackDiagnostics<'a> {
    pub channel: &'static str,
    pub id: &'a str,
    // The provenance index uses the logical asset even for an absolute path or OVK entry.
    pub asset: String,
    location: Option<String>,
    pub state: &'static str,
    pub position_ms: u128,
    pub volume: f32,
}
impl TrackDiagnostics<'_> {
    pub fn source_path(&self) -> &str {
        self.location.as_deref().unwrap_or(&self.asset)
    }
}
impl Audio {
    pub fn inactive() -> Self {
        Self {
            effects: Vec::new(),
            ambient: Vec::new(),
            device: None,
            music: None,
            outgoing: None,
            switch_gain: 1.,
            pending_duck: 1.,
            score_loader: score::Loader::default(),
            decoded_music: Vec::new(),
            voice: None,
            nature: None,
            nature_enabled: false,
            theme: "",
            music_gain: 1.,
            voice_id: None,
            voice_offset_ms: 0,
            preview: None,
            preview_id: None,
            preview_music: None,
            preview_pending: None,
            album: None,
            album_pending: None,
            album_worker: None,
            album_duck: 1.,
            album_error: None,
            album_gain: 0.65,
            preview_mix: None,
            title_select: None,
            choice_hover: None,
            hover_asset: "assets/audio/choice-hover.wav",
            settings: AudioSettings::default(),
            focused: true,
            duck_gain: 1.,
            preview_duck_gain: 1.,
            menu_music_gain: 1.,
            settings_blend: 0.,
            music_preview_blend: 0.,
        }
    }
    pub fn new() -> Self {
        let mut result = Self::inactive();
        #[cfg(not(target_os = "horizon"))]
        let opened = DeviceSinkBuilder::open_default_sink().map(|mut device| {
            device.log_on_drop(false);
            device
        });
        #[cfg(target_os = "horizon")]
        let opened = MixerDeviceSink::open();
        result.device = match opened {
            Ok(device) => Some(device),
            Err(error) => {
                eprintln!("Audio device unavailable: {error}");
                None
            }
        };
        if let Some(device) = &result.device {
            let player = Player::connect_new(device.mixer());
            if let Ok(audio) = decode_audio(effect_data("SIZEN").unwrap_or_default())
                .inspect_err(|e| sources::failed("effect", "SIZEN", e))
            {
                player.append(audio.repeat_infinite());
                player.set_volume(0.035 * result.settings.bus_gain(AudioBus::Effects, true));
                player.pause();
                result.nature = Some(player);
            }
        }
        result
    }
    pub fn available(&self) -> bool {
        self.device.is_some()
    }
    pub fn play_effect(&mut self, resource: &str, channel: usize) {
        if channel >= 8 {
            return;
        }
        self.effects.retain(|track| {
            if track.channel == channel {
                if let Some(p) = &track.player {
                    p.stop();
                }
                false
            } else {
                true
            }
        });
        let player = self.device.as_ref().and_then(|device| {
            let bytes = effect_data(resource)?;
            let decoded = decode_audio(bytes)
                .inspect_err(|e| sources::failed("effect", resource, e))
                .ok()?;
            let player = Player::connect_new(device.mixer());
            player.set_volume(self.settings.bus_gain(AudioBus::Effects, self.focused));
            player.append(decoded);
            Some(player)
        });
        self.effects.push(EffectTrack {
            channel,
            resource: resource.into(),
            player,
        });
    }
    pub fn stop_effects(&mut self) {
        for track in self.effects.drain(..) {
            if let Some(player) = track.player {
                player.stop();
            }
        }
        self.stop_ambient();
    }
    pub fn stop_ambient(&mut self) {
        for track in self.ambient.drain(..) {
            if let Some(player) = track.player {
                player.stop();
            }
        }
    }
    pub fn sync_ambient(
        &mut self,
        states: &std::collections::HashMap<usize, clannad_remake::direction::MusicState>,
        now: u64,
    ) {
        self.ambient.retain(|track| {
            let keep = states.get(&track.channel).is_some_and(|state| {
                state.resource.as_deref() == Some(&track.resource)
                    && state.started_ms == track.started_ms
                    && (state.gain(now) > 0. || state.fade_to > 0.)
            });
            if !keep && let Some(player) = &track.player {
                player.stop();
            }
            keep
        });
        for (&channel, state) in states {
            let Some(resource) = &state.resource else {
                continue;
            };
            let gain = state.gain(now);
            if gain == 0. && state.fade_to == 0. {
                continue;
            }
            if !self.ambient.iter().any(|track| track.channel == channel) {
                let player = self.device.as_ref().and_then(|device| {
                    let source = decode_audio(effect_data(resource)?)
                        .inspect_err(|e| sources::failed("effect", resource, e))
                        .ok()?;
                    let duration_ms = source
                        .total_duration()
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let elapsed = now.saturating_sub(state.started_ms);
                    let offset = if state.looping && duration_ms > 0 {
                        elapsed % duration_ms
                    } else {
                        elapsed
                    };
                    let player = Player::connect_new(device.mixer());
                    player.set_volume(0.);
                    if state.looping {
                        let mut source = source.repeat_infinite();
                        let _ = source.try_seek(std::time::Duration::from_millis(offset));
                        player.append(source);
                    } else if duration_ms == 0 || offset < duration_ms {
                        let mut source = source;
                        let _ = source.try_seek(std::time::Duration::from_millis(offset));
                        player.append(source);
                    }
                    Some(player)
                });
                self.ambient.push(AmbientTrack {
                    channel,
                    resource: resource.clone(),
                    started_ms: state.started_ms,
                    gain,
                    player,
                });
            }
            let track = self
                .ambient
                .iter_mut()
                .find(|track| track.channel == channel)
                .unwrap();
            track.gain = gain;
            if let Some(player) = &track.player {
                player.set_volume(gain * self.settings.bus_gain(AudioBus::Effects, self.focused));
            }
        }
    }
    pub fn play_title_select(&mut self) {
        if let Some(old) = self.title_select.take() {
            old.stop();
        }
        let Some(device) = &self.device else { return };
        let Some(bytes) = effect_data("TRET") else {
            return;
        };
        match decode_audio(bytes) {
            Ok(source) => {
                let player = Player::connect_new(device.mixer());
                player.set_volume(self.settings.bus_gain(AudioBus::System, self.focused));
                player.append(source);
                self.title_select = Some(player);
            }
            Err(error) => {
                eprintln!("Title selection sound decode failed: {error}");
                sources::failed("effect", "TRET", &error);
            }
        }
    }
    pub fn play_choice_hover(&mut self) {
        if let Some(bytes) = effect_data("S00") {
            self.play_hover(bytes, "assets/audio/choice-hover.wav");
        }
    }
    pub fn play_menu_hover(&mut self) {
        if let Some(bytes) = generated_sound_data() {
            self.play_hover(bytes, "assets/audio/menu-hover.wav");
        }
    }
    fn play_hover(&mut self, bytes: impl AsRef<[u8]> + Send + Sync + 'static, asset: &'static str) {
        self.hover_asset = asset;
        if let Some(old) = self.choice_hover.take() {
            old.stop();
        }
        let Some(device) = &self.device else { return };
        match decode_audio(bytes) {
            Ok(source) => {
                let player = Player::connect_new(device.mixer());
                player.set_volume(self.choice_hover_gain());
                player.append(source);
                self.choice_hover = Some(player);
            }
            Err(error) => eprintln!("UI hover sound decode failed ({asset}): {error}"),
        }
    }
    pub fn set_theme(&mut self, theme: &'static str) {
        self.score_loader.cancel();
        if self.theme != theme {
            self.restore_music(theme, 0, true);
        } else {
            self.set_music_gain(1.);
        }
    }
    pub fn restore_music(&mut self, theme: &'static str, elapsed_ms: u64, looping: bool) {
        self.start_score(theme, elapsed_ms, looping, 1.);
    }
    fn needs_score_decode(&self, theme: &'static str) -> bool {
        self.device.is_some()
            && !matches!(theme, "OP00" | TV_ENDING | "title")
            && self.cached_music(theme).is_none()
    }

    pub fn prefetch_score(&mut self, theme: Option<&'static str>) {
        if self.outgoing.is_some() {
            return;
        }
        let next = theme.filter(|&name| self.needs_score_decode(name));
        if cfg!(target_os = "horizon") && next.is_some() && !self.score_loader.busy() {
            // The prefetched score is a third track in memory next to the current one and the
            // previous one cached for going back. Make room for it (estimated at the per-track
            // cap; its size is unknown until decoded) by dropping older cache entries, never
            // the newest (the playing track, also held by its Player).
            while self.decoded_music.len() > 1
                && self.retained_pcm_bytes() + MUSIC_CACHE_MAX_TRACK_BYTES > MUSIC_PCM_BUDGET
            {
                self.decoded_music.remove(0);
            }
        }
        self.score_loader.prefetch(next);
    }

    fn begin_switch(&mut self, theme: &'static str, gain: f32) {
        // The crossfade runs from whatever level the duck reached.
        let previous_gain = self.music_gain * self.switch_gain * self.pending_duck;
        self.pending_duck = 1.;
        self.finish_switch();
        if let Some(old) = self.music.take() {
            if !matches!(theme, "OP00" | TV_ENDING)
                && !matches!(self.theme, "OP00" | TV_ENDING)
                && !old.is_paused()
                && !old.empty()
                && old.volume() > 0.
            {
                self.outgoing = Some((old, previous_gain));
                self.switch_gain = 0.;
            } else {
                old.stop();
            }
        }
        // Install the script envelope before the first sample hits the mixer.
        self.music_gain = gain.clamp(0., 1.);
        self.theme = theme;
        if let Some(nature) = &self.nature {
            if !self.nature_enabled || matches!(theme, "fantasy" | "title") {
                nature.pause();
            } else {
                nature.play();
            }
        }
    }

    pub fn start_score(&mut self, theme: &'static str, elapsed_ms: u64, looping: bool, gain: f32) {
        // Leave the audible player alone until a replacement is ready. Skipping
        // over an in-flight request must not cut off the last audible score.
        if self.needs_score_decode(theme) {
            if matches!(self.theme, "OP00" | TV_ENDING) {
                self.stop_score();
            }
            match self.score_loader.request(theme, elapsed_ms, looping, gain) {
                Ok(()) => {
                    self.poll_score();
                    return;
                }
                Err(error) => eprintln!("Background music worker unavailable: {error}"),
            }
        }
        self.score_loader.cancel();
        self.begin_switch(theme, gain);
        let Some(device) = &self.device else { return };
        if theme == TV_ENDING {
            // Movie sound is a single seekable stream, including dialogue and music.
            let bytes = music_bytes(theme);
            let byte_len = bytes.len() as u64;
            let source = Decoder::builder()
                .with_data(Cursor::new(bytes))
                .with_byte_len(byte_len)
                .with_seekable(true)
                .build();
            match source {
                Ok(mut source) => {
                    let player = Player::connect_new(device.mixer());
                    player.set_volume(self.music_output_gain());
                    if elapsed_ms > 0
                        && let Err(error) =
                            source.try_seek(std::time::Duration::from_millis(elapsed_ms))
                    {
                        eprintln!("TV ending seek failed: {error}");
                    }
                    player.append(source);
                    self.music = Some(player);
                }
                Err(error) => eprintln!("TV ending soundtrack decode failed: {error}"),
            }
            return;
        }
        // Movie clocks, title playback and warm seeks retain their immediate path.
        let loaded = match self.cached_music(theme) {
            Some(source) => Ok(source),
            None => decode_score(&sources::current(), theme, &|| false),
        };
        self.install_score(loaded, elapsed_ms, looping);
    }
    pub fn cancel_pending_score(&mut self) {
        if self.score_loader.busy() {
            self.score_loader.cancel();
        }
    }
    fn poll_score(&mut self) {
        // Don't discard the louder half of a still-running handoff. Explicit
        // script stops and movies bypass this path and take effect immediately.
        if self.outgoing.is_some() {
            return;
        }
        if let Some((decoded, play)) = self.score_loader.poll() {
            self.begin_switch(play.theme, play.gain);
            self.install_score(decoded, play.offset_ms, play.looping);
        }
    }
    fn install_score(
        &mut self,
        loaded: anyhow::Result<MusicSource>,
        elapsed_ms: u64,
        looping: bool,
    ) {
        if self.device.is_none() {
            return;
        }
        let theme = self.theme;
        match loaded {
            Ok(mut source) => {
                source.set_looping(looping);
                self.cache_music(theme, source.clone());
                let Some(device) = &self.device else { return };
                if let Err(error) = source.try_seek(std::time::Duration::from_millis(elapsed_ms)) {
                    eprintln!("Music restore seek failed: {error}");
                }
                let player = Player::connect_new(device.mixer());
                player.set_volume(self.music_output_gain());
                player.append(source);
                self.music = Some(player);
            }
            Err(error) => {
                eprintln!("Music decode failed: {error}");
                sources::failed("music", theme, &error);
            }
        }
    }
    fn cached_music(&self, theme: &str) -> Option<MusicSource> {
        self.decoded_music
            .iter()
            .rev()
            .find(|(cached, _)| *cached == theme)
            .map(|(_, source)| source.clone())
    }

    /// Keep the two most recent decoded tracks so scene switches back and
    /// forth skip the decode entirely. A track over the size cap is kept
    /// alone: two long BGMs of PCM are not worth the memory.
    fn cache_music(&mut self, theme: &'static str, source: MusicSource) {
        self.decoded_music.retain(|(cached, _)| *cached != theme);
        self.decoded_music.push((theme, source));
        while self.decoded_music.len() > 2 {
            self.decoded_music.remove(0);
        }
        if self.decoded_music.len() == 2
            && self
                .decoded_music
                .iter()
                .any(|(_, source)| source.pcm_bytes() > MUSIC_CACHE_MAX_TRACK_BYTES)
        {
            self.decoded_music.remove(0);
        }
        // Total PCM budget: two mid-size tracks plus a prefetched third used to
        // peak past 100 MiB; evict oldest (never the newest/current) over 64.
        // An entry a Player still holds (the outgoing track of a crossfade) frees
        // nothing when dropped here, so it only counts once that Player is gone;
        // prefetch_score makes room for the prefetched third before it decodes.
        while self.decoded_music.len() > 1
            && !self.decoded_music[0].1.shared()
            && self
                .decoded_music
                .iter()
                .map(|(_, source)| source.pcm_bytes())
                .sum::<u64>()
                > MUSIC_PCM_BUDGET
        {
            self.decoded_music.remove(0);
        }
    }
    pub fn suspend_title(&mut self) {
        self.finish_switch();
        self.pause_scene_audio();
        if let Some(player) = &self.music {
            player.pause();
        }
    }
    pub fn leave_album(&mut self) {
        self.album_pending = None;
        self.album_duck = 1.;
        self.album = None;
        self.resume_title();
    }
    pub fn resume_title(&mut self) {
        if self.theme == "title"
            && let Some(player) = &self.music
        {
            player.play();
        }
    }
    pub fn album_start(&mut self, theme: &'static str, pos: u64) -> anyhow::Result<()> {
        if self.device.is_none() {
            anyhow::bail!("音频设备不可用");
        }
        self.album_error = None;
        // A new cue supersedes any load still in flight; dropping the
        // pending cue cancels it and the single worker skips it.
        self.album_pending = None;
        if self.album_worker.is_none() {
            let (tx, jobs) = mpsc::channel::<AlbumJob>();
        clannad_remake::spawn_worker(
            std::thread::Builder::new().name("album-load".into()), 1, move || {
                    while let Ok(mut job) = jobs.recv() {
                        // Latest cue wins: drain anything queued behind
                        // this job so stale switches never decode.
                        while let Ok(next) = jobs.try_recv() {
                            job = next;
                        }
                        let cancelled = || job.live.strong_count() == 0;
                        if cancelled() {
                            continue;
                        }
                        clannad_remake::content::select_work(&job.work);
                        let mut loaded = load_album_track(job.theme, job.pos, &cancelled);
                        if loaded.is_err() && !cancelled() {
                            // One retry for a transient SD read failure
                            // instead of surfacing "无法播放" at once.
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            if !cancelled() {
                                loaded = load_album_track(job.theme, job.pos, &cancelled);
                            }
                        }
                        let _ = job.result.send(loaded);
                    }
            })?;
            self.album_worker = Some(tx);
        }
        let live = Arc::new(());
        let (tx, rx) = mpsc::channel();
        let job = AlbumJob {
            theme,
            pos,
            work: clannad_remake::content::active_work(),
            live: Arc::downgrade(&live),
            result: tx,
        };
        if self.album_worker.as_ref().unwrap().send(job).is_err() {
            self.album_worker = None;
            anyhow::bail!("曲目加载线程已停止");
        }
        self.album_pending = Some(AlbumPending {
            theme,
            _live: live,
            result: rx,
            paused: false,
            seek_ms: None,
        });
        Ok(())
    }
    fn poll_album(&mut self) {
        let Some(pending) = &self.album_pending else {
            return;
        };
        let loaded = match pending.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(anyhow::anyhow!("曲目加载线程已停止")),
        };
        let pending = self.album_pending.take().unwrap();
        match loaded {
            Ok(mut source) => {
                if let Some(ms) = pending.seek_ms
                    && let Err(error) = source.try_seek(std::time::Duration::from_millis(ms))
                {
                    eprintln!("Album seek failed: {error}");
                }
                let Some(device) = &self.device else { return };
                if let Some((_, old)) = self.album.take() {
                    old.stop();
                }
                let player = Player::connect_new(device.mixer());
                player.set_volume(self.album_output_gain());
                player.append(source);
                if pending.paused {
                    player.pause();
                }
                self.album = Some((pending.theme, player));
            }
            Err(error) => {
                eprintln!("Album track {} load failed: {error}", pending.theme);
                // The room already shows the requested track; keeping the
                // previous one audible would let it drive that track's
                // progress, pause and end-of-track step.
                if let Some((_, old)) = self.album.take() {
                    old.stop();
                }
                self.album_error = Some((pending.theme, error.to_string()));
            }
        }
    }
    pub fn take_album_error(&mut self) -> Option<(&'static str, String)> {
        self.album_error.take()
    }
    pub fn album_toggle(&mut self) {
        if let Some(pending) = &mut self.album_pending {
            pending.paused = !pending.paused;
        }
        if let Some((_, player)) = &self.album {
            if player.is_paused() {
                player.play();
            } else {
                player.pause();
            }
        }
    }
    /// (theme, position, playing, ended) of the loading or playing track.
    pub fn album_status(&self) -> Option<(&'static str, u64, bool, bool)> {
        if let Some(pending) = &self.album_pending {
            return Some((pending.theme, pending.seek_ms.unwrap_or(0), !pending.paused, false));
        }
        self.album.as_ref().map(|(theme, p)| {
            (*theme, p.get_pos().as_millis() as u64, !p.is_paused(), p.empty())
        })
    }
    pub fn album_seek(&mut self, ms: u64) -> anyhow::Result<()> {
        if let Some(pending) = &mut self.album_pending {
            pending.seek_ms = Some(ms);
            return Ok(());
        }
        if let Some((_, player)) = &self.album {
            player.try_seek(std::time::Duration::from_millis(ms))?;
        }
        Ok(())
    }
    pub fn album_volume(&mut self, gain: f32) {
        self.album_gain = gain.clamp(0., 1.);
        if let Some((_, player)) = &self.album {
            player.set_volume(self.album_output_gain());
        }
    }
    fn album_output_gain(&self) -> f32 {
        self.settings.bus_gain(AudioBus::Music, self.focused) * self.album_gain * self.album_duck
    }
    pub fn play_voice(&mut self, id: Option<&str>) {
        self.voice_offset_ms=0;
        self.voice_id = None;
        if let Some(old) = self.voice.take() {
            old.stop()
        }
        let Some(bytes) = id.and_then(voice_data) else {
            return;
        };
        self.voice_id = id.map(str::to_owned);
        let Some(device) = &self.device else { return };
        match decode_audio(bytes) {
            Ok(audio) => {
                let player = Player::connect_new(device.mixer());
                player.set_volume(self.voice_output_gain());
                player.append(audio);
                self.voice = Some(player);
            }
            Err(error) => {
                eprintln!("Voice decode failed: clip={id:?} error={error}");
                sources::failed("voice", id.unwrap_or("unknown"), &error);
            }
        }
    }

    /// Spoken ending captions have their own saved clock, independent of the last dialogue.
    pub fn play_caption_voice_at(&mut self, id: &str, position_ms: u64) {
        self.play_voice(None);
        let Some(bytes)=voice_data(id) else { return; };
        self.voice_id=Some(id.to_owned());
        self.voice_offset_ms=position_ms as u128;
        let Some(device)=&self.device else { return; };
        let Ok(mut audio)=decode_audio(bytes).inspect_err(|e| sources::failed("voice", id, e)) else { return; };
        let player=Player::connect_new(device.mixer());
        player.set_volume(self.voice_output_gain());
        if audio.total_duration().is_none_or(|duration| position_ms < duration.as_millis() as u64) {
            if let Err(error)=audio.try_seek(std::time::Duration::from_millis(position_ms)) {eprintln!("Caption voice seek failed: clip={id} error={error}");return;}
            player.append(audio);
        }
        self.voice=Some(player);
    }

    /// Settings samples have their own player, leaving the paused story clip intact.
    pub fn preview_voice(&mut self, group: usize) {
        let Some(id) = voice_preview_id(group) else {
            return;
        };
        self.preview_clip(id);
    }

    pub fn preview_clip(&mut self, id: &str) {
        self.stop_preview();
        self.preview_id = Some(id.into());
        self.spawn_preview(Some(id.to_owned()), false);
    }

    /// Load preview voice/music on a side thread (see PreviewPending);
    /// `poll_preview` installs each part as it arrives. Previews never
    /// seek, so their decoders skip the seek-table scan.
    fn spawn_preview(&mut self, voice_id: Option<String>, music: bool) {
        let voice_pending = voice_id.is_some();
        let remaining = usize::from(voice_pending) + usize::from(music);
        if remaining == 0 {
            return;
        }
        let work = clannad_remake::content::active_work();
        let live = Arc::new(());
        let weak = Arc::downgrade(&live);
        let (tx, rx) = mpsc::channel();
        let spawned = clannad_remake::spawn_worker(
            std::thread::Builder::new().name("preview-load".into()), 1, move || {
                clannad_remake::content::select_work(&work);
                let cancelled = || weak.strong_count() == 0;
                if let Some(id) = &voice_id {
                    if cancelled() {
                        return;
                    }
                    let loaded = voice_data(id).map(decode_audio_unseekable);
                    if tx.send(PreviewLoad::Voice(loaded)).is_err() || cancelled() {
                        return;
                    }
                }
                if music && !cancelled() {
                    let bytes = music_bytes("nagisa");
                    let loaded = if bytes.is_empty() {
                        Err(anyhow::anyhow!("Missing audio: music/nagisa"))
                    } else {
                        decode_audio_unseekable(bytes)
                    };
                    let _ = tx.send(PreviewLoad::Music(loaded));
                }
            });
        match spawned {
            Ok(_) => {
                self.preview_pending = Some(PreviewPending {
                    _live: live,
                    result: rx,
                    remaining,
                    voice_pending,
                });
            }
            Err(error) => eprintln!("Preview load thread unavailable: {error}"),
        }
    }

    fn poll_preview(&mut self) {
        loop {
            let Some(pending) = &self.preview_pending else {
                return;
            };
            let loaded = match pending.result.try_recv() {
                Ok(loaded) => loaded,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => {
                    self.preview_pending = None;
                    return;
                }
            };
            let pending = self.preview_pending.as_mut().unwrap();
            pending.remaining = pending.remaining.saturating_sub(1);
            if matches!(loaded, PreviewLoad::Voice(_)) {
                pending.voice_pending = false;
            }
            if pending.remaining == 0 {
                self.preview_pending = None;
            }
            match loaded {
                PreviewLoad::Voice(Some(Ok(source))) => {
                    if let Some(device) = &self.device {
                        let player = Player::connect_new(device.mixer());
                        player.set_volume(self.preview_output_gain());
                        player.append(source);
                        self.preview = Some(player);
                    }
                }
                PreviewLoad::Voice(Some(Err(error))) => {
                    let id = self.preview_id.as_deref().unwrap_or("unknown");
                    eprintln!("Voice preview decode failed: clip={id} error={error}");
                    sources::failed("voice", id, &error);
                }
                // No bytes anywhere: stay silent, as the synchronous path did.
                PreviewLoad::Voice(None) => {}
                PreviewLoad::Music(Ok(source)) => {
                    if let Some(device) = &self.device {
                        let player = Player::connect_new(device.mixer());
                        player.set_volume(self.preview_music_gain());
                        player.append(source.take_duration(std::time::Duration::from_secs(20)));
                        self.preview_music = Some(player);
                    }
                }
                PreviewLoad::Music(Err(error)) => {
                    eprintln!("Music preview decode failed: {error}");
                }
            }
        }
    }

    pub fn previewing_character(&self, group: usize) -> bool {
        voice_preview_id(group).is_some_and(|id| self.previewing_clip(id))
    }

    pub fn previewing_clip(&self, id: &str) -> bool {
        // A clip still loading counts as previewing, so tapping it again
        // cancels instead of restarting the load.
        self.preview_id.as_deref() == Some(id)
            && (self
                .preview
                .as_ref()
                .is_some_and(|p| !p.empty() && !p.is_paused())
                || self
                    .preview_pending
                    .as_ref()
                    .is_some_and(|pending| pending.voice_pending))
    }
    pub fn active_preview_mix(&self) -> Option<PreviewMix> {
        self.preview_mix.filter(|_| {
            self.preview_pending.is_some()
                || [&self.preview, &self.preview_music]
                    .into_iter()
                    .flatten()
                    .any(|p| !p.empty() && !p.is_paused())
        })
    }
    /// A bounded settings audition never advances or replaces the story players.
    pub fn toggle_preview_mix(&mut self, mode: PreviewMix) {
        let was_playing = self.active_preview_mix() == Some(mode);
        self.stop_preview();
        if was_playing {
            return;
        }
        let voice_id = matches!(mode, PreviewMix::Voice | PreviewMix::Both)
            .then(|| voice_preview_id(0))
            .flatten()
            .map(str::to_owned);
        if let Some(id) = &voice_id {
            self.preview_id = Some(id.clone());
        }
        self.spawn_preview(
            voice_id,
            matches!(mode, PreviewMix::Music | PreviewMix::Both),
        );
        self.preview_mix = Some(mode);
    }
    pub fn stop_preview(&mut self) {
        // Dropping the pending cue cancels its load thread.
        self.preview_pending = None;
        if let Some(player) = self.preview_music.take() {
            player.stop();
        }
        if let Some(player) = self.preview.take() {
            player.stop();
        }
        self.preview_id = None;
        self.preview_mix = None;
    }

    pub(crate) fn diagnostics(&self) -> Vec<TrackDiagnostics<'_>> {
        let track =
            |channel, id, asset, player: Option<&Player>, expected_volume| TrackDiagnostics {
                channel,
                id,
                asset,
                location: None,
                state: if !self.available() {
                    "unavailable"
                } else if let Some(player) = player {
                    if player.empty() {
                        "finished"
                    } else if player.is_paused() {
                        "paused"
                    } else {
                        "playing"
                    }
                } else {
                    "not_loaded"
                },
                position_ms: player.map_or(0, |p| p.get_pos().as_millis()),
                volume: player.map_or(expected_volume, Player::volume),
            };
        let mut result = Vec::new();
        for effect in &self.effects {
            result.push(track(
                [
                    "pcm0", "pcm1", "pcm2", "pcm3", "pcm4", "pcm5", "pcm6", "pcm7",
                ][effect.channel],
                &effect.resource,
                format!("assets/audio/effect-{}.wav", effect.resource),
                effect.player.as_ref(),
                self.settings.bus_gain(AudioBus::Effects, self.focused),
            ));
        }
        for ambient in &self.ambient {
            result.push(track(
                [
                    "ambient0",
                    "ambient1",
                    "ambient2",
                    "ambient3",
                    "ambient4",
                    "ambient5",
                    "ambient6",
                    "ambient7",
                    "ambient8",
                    "ambient9",
                    "ambient10",
                    "ambient11",
                    "ambient12",
                    "ambient13",
                    "ambient14",
                    "ambient15",
                ][ambient.channel],
                &ambient.resource,
                format!("assets/audio/effect-{}.wav", ambient.resource),
                ambient.player.as_ref(),
                ambient.gain * self.settings.bus_gain(AudioBus::Effects, self.focused),
            ));
        }
        if self.theme == TV_ENDING {
            result.push(track(
                "bgm",
                TV_ENDING,
                "assets/cinematics/tv-ending/soundtrack.ogg".into(),
                self.music.as_ref(),
                self.music_output_gain(),
            ));
        } else if !self.theme.is_empty() {
            let spec = music::specification(self.theme);
            result.push(track(
                "bgm",
                spec.resource.as_str(),
                spec.asset.clone(),
                self.music.as_ref(),
                self.music_output_gain(),
            ));
        }
        if let Some((theme, player)) = &self.album {
            let spec = music::specification(theme);
            result.push(track(
                "album",
                spec.resource.as_str(),
                spec.asset.clone(),
                Some(player),
                self.album_output_gain(),
            ));
        }
        if let Some(id) = self.voice_id.as_deref() {
            result.push(track(
                "voice",
                id,
                format!("assets/audio/voice-{id}.ogg"),
                self.voice.as_ref(),
                self.voice_output_gain(),
            ));
            result.last_mut().unwrap().position_ms += self.voice_offset_ms;
        }
        if self.preview_music.is_some() {
            result.push(track(
                "preview_music",
                "BGM02A",
                "assets/audio/nagisa.ogg".into(),
                self.preview_music.as_ref(),
                self.preview_music_gain(),
            ));
        }
        if let Some(id) = self.preview_id.as_deref() {
            result.push(track(
                "preview",
                id,
                format!("assets/audio/voice-{id}.ogg"),
                self.preview.as_ref(),
                self.preview_output_gain(),
            ));
        }
        result.push(track(
            "ambience",
            "SIZEN",
            "assets/audio/nature.wav".into(),
            self.nature.as_ref(),
            0.035 * self.settings.bus_gain(AudioBus::Effects, self.focused),
        ));
        if self.title_select.is_some() {
            result.push(track(
                "sfx",
                "TRET",
                "assets/audio/title-select.wav".into(),
                self.title_select.as_ref(),
                self.settings.bus_gain(AudioBus::System, self.focused),
            ));
        }
        if self.choice_hover.is_some() {
            result.push(track(
                "sfx",
                if self.hover_asset == "assets/audio/menu-hover.wav" {
                    "MENU_HOVER"
                } else {
                    "S00"
                },
                self.hover_asset.into(),
                self.choice_hover.as_ref(),
                self.choice_hover_gain(),
            ));
        }
        for entry in &mut result {
            let kind = match entry.channel {
                "voice" | "preview" => Some("voice"),
                "bgm" | "album" if entry.id == TV_ENDING => Some("anime"),
                "bgm" | "album" | "preview_music" => Some("music"),
                "ambience" => Some("effect"),
                "sfx" if matches!(entry.id, "TRET" | "S00") => Some("effect"),
                "sfx" if entry.id == "MENU_HOVER" => Some("generated"),
                channel if channel.starts_with("pcm") || channel.starts_with("ambient") => {
                    Some("effect")
                }
                _ => None,
            };
            entry.location = kind.and_then(|kind| sources::current().selected(kind, entry.id));
        }
        result
    }
    pub fn speaking(&self) -> bool {
        self.voice_output_gain() > 0. && self.voice.as_ref().is_some_and(|v| !v.empty())
    }
    pub fn set_outdoor_ambience(&mut self, enabled: bool) {
        self.nature_enabled = enabled;
        if let Some(nature) = &self.nature {
            if enabled && !matches!(self.theme, "fantasy" | "title" | "") {
                nature.play();
            } else {
                nature.pause();
            }
        }
    }
    fn finish_switch(&mut self) {
        if let Some((old, _)) = self.outgoing.take() {
            old.stop();
        }
        self.switch_gain = 1.;
    }
    pub fn stop_music(&mut self) {
        self.score_loader.cancel();
        self.stop_score();
        // The decoded tracks are only needed while music is playing. Leaving them here kept
        // the last BGMs' PCM (tens of MiB) after the music had stopped.
        self.decoded_music.clear();
    }
    /// PCM bytes of the cached BGMs, for the Switch memory log. Zero when nothing is decoded.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub fn retained_pcm_bytes(&self) -> u64 {
        self.decoded_music
            .iter()
            .map(|(_, source)| source.pcm_bytes())
            .sum()
    }
    // Scripted silence ends playback but can precede an already prepared cue.
    pub fn stop_score(&mut self) {
        self.cancel_pending_score();
        if self.theme.is_empty() {
            return;
        }
        self.finish_switch();
        self.pending_duck = 1.;
        if let Some(player) = self.music.take() {
            player.stop();
        }
        self.theme = "";
        if let Some(nature) = &self.nature {
            nature.pause();
        }
    }
    pub fn set_music_gain(&mut self, gain: f32) {
        let gain = gain.clamp(0., 1.);
        if self.score_loader.set_gain(gain) {
            return;
        }
        self.music_gain = gain;
        if let Some(player) = &self.music {
            player.set_volume(self.music_output_gain());
        }
    }
    pub fn pause_scene_audio(&mut self) {
        // Movie audio follows the frozen picture; ordinary BGM keeps playing in menus.
        if matches!(self.theme, "OP00" | TV_ENDING)
            && let Some(player) = &self.music
        {
            player.pause();
        }
        for track in &self.ambient {
            if let Some(player) = &track.player {
                player.pause();
            }
        }
        for effect in &self.effects {
            if let Some(p) = &effect.player {
                p.pause();
            }
        }
        // Hover ticks are transient feedback, never queued across a menu visit.
        if let Some(player) = &self.choice_hover {
            player.stop();
        }
        self.stop_preview();
        // title_select is transient UI feedback (like hover ticks):
        // pausing it here silenced entering Settings from the title
        // and replayed it late on return.
        for player in [&self.voice, &self.nature].into_iter().flatten() {
            player.pause();
        }
    }
    pub fn resume_scene_audio(&mut self) {
        if matches!(self.theme, "OP00" | TV_ENDING)
            && let Some(player) = &self.music
        {
            player.play();
        }
        for track in &self.ambient {
            if let Some(player) = &track.player {
                player.play();
            }
        }
        for effect in &self.effects {
            if let Some(p) = &effect.player {
                p.play();
            }
        }
        self.stop_preview();
        for player in [&self.voice].into_iter().flatten() {
            player.play();
        }
        if self.nature_enabled && !matches!(self.theme, "fantasy" | "title" | "") {
            if let Some(nature) = &self.nature {
                nature.play();
            }
        }
    }
    pub fn apply_settings(&mut self, settings: &AudioSettings) {
        self.settings = settings.clone();
        self.settings.normalize();
        if !self.settings.bgm_ducking {
            self.duck_gain = 1.;
            self.preview_duck_gain = 1.;
        }
        self.refresh_mix();
    }

    /// The Switch's HOME menu and sleep: stop feeding audout until the game is back.
    #[cfg(target_os = "horizon")]
    pub fn pause_output(&self, paused: bool) {
        if let Some(device) = &self.device {
            device.set_paused(paused);
        }
    }
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        self.refresh_mix();
    }

    /// Recompute as clips finish; fades are deterministic and do not alter playback time.
    pub fn update_mix(&mut self, delta_ms: u64, context: MusicContext) {
        self.poll_album();
        // Sink the audible album track while its replacement loads, so
        // a switch is heard when requested and the install is a fade
        // up from the ducked level, not a hard cut at full volume. A
        // failed load lets the old track recover at the same rate.
        let album_duck_step = (1. - MUSIC_DUCK_GAIN) * delta_ms as f32 / MUSIC_DUCK_MS;
        self.album_duck = approach_gain(
            self.album_duck,
            if self.album_pending.is_some() {
                MUSIC_DUCK_GAIN
            } else {
                1.
            },
            album_duck_step,
        );
        self.poll_preview();
        if self.outgoing.is_some() {
            self.switch_gain =
                approach_gain(self.switch_gain, 1., delta_ms as f32 / MUSIC_SWITCH_MS);
            if self.switch_gain >= 1. {
                self.finish_switch();
            }
        }
        // Time spent waiting for the decoder is not part of a new crossfade.
        self.poll_score();
        // Sink the audible track while its replacement decodes, so the
        // switch is heard when it is requested, not when the PCM lands.
        // A cancelled cue lets it recover at the same rate. Prefetch is
        // not busy, so a speculative decode never ducks the scene.
        let duck_step = (1. - MUSIC_DUCK_GAIN) * delta_ms as f32 / MUSIC_DUCK_MS;
        self.pending_duck = if self.score_loader.busy() {
            approach_gain(self.pending_duck, MUSIC_DUCK_GAIN, duck_step)
        } else {
            approach_gain(self.pending_duck, 1., duck_step)
        };
        let duck_target = if self.settings.bgm_ducking {
            self.settings.bgm_duck_volume
        } else {
            1.
        };
        let duck_step = delta_ms as f32 / 180.;
        // Freeze the dialogue mix with the paused line, including a half-finished fade.
        if !self.voice.as_ref().is_some_and(Player::is_paused) {
            let target = if self.speaking() { duck_target } else { 1. };
            self.duck_gain = approach_gain(self.duck_gain, target, duck_step);
        }
        let preview_speaking = self.preview_output_gain() > 0.
            && self
                .preview
                .as_ref()
                .is_some_and(|p| !p.empty() && !p.is_paused());
        self.preview_duck_gain = approach_gain(
            self.preview_duck_gain,
            if preview_speaking { duck_target } else { 1. },
            duck_step,
        );
        let (menu_gain, settings_blend) = match context {
            MusicContext::Scene => (1., 0.),
            MusicContext::Pause => (PAUSE_MENU_MUSIC_GAIN, 0.),
            MusicContext::Settings => (1., 1.),
        };
        let menu_step = delta_ms as f32 / PAUSE_MENU_FADE_MS;
        self.menu_music_gain = approach_gain(
            self.menu_music_gain,
            menu_gain,
            (1. - PAUSE_MENU_MUSIC_GAIN) * menu_step,
        );
        self.settings_blend = approach_gain(self.settings_blend, settings_blend, menu_step);
        let preview_music_playing = self
            .preview_music
            .as_ref()
            .is_some_and(|p| !p.empty() && !p.is_paused());
        self.music_preview_blend = approach_gain(
            self.music_preview_blend,
            if preview_music_playing { 1. } else { 0. },
            delta_ms as f32 / MUSIC_PREVIEW_FADE_MS,
        );
        self.refresh_mix();
    }

    pub fn stop_voice_for_advance(&mut self) {
        if !self.settings.continue_voice {
            self.play_voice(None);
        }
    }

    fn music_output_gain(&self) -> f32 {
        // The score schedules the OP on the music player to keep it in sync on restore.
        if matches!(self.theme, "OP00" | TV_ENDING) {
            return self.settings.bus_gain(AudioBus::Movie, self.focused) * self.music_gain;
        }
        self.score_bus_gain() * self.music_gain * self.switch_gain * self.pending_duck
    }

    fn score_bus_gain(&self) -> f32 {
        // In settings a paused line should not lower the level used to adjust the sliders.
        let dialogue_gain = self.duck_gain + (1. - self.duck_gain) * self.settings_blend;
        self.settings.bus_gain(AudioBus::Music, self.focused)
            * dialogue_gain.min(self.preview_duck_gain)
            * self.menu_music_gain
            * (1. - self.music_preview_blend)
    }

    fn preview_music_gain(&self) -> f32 {
        self.settings.bus_gain(AudioBus::Music, self.focused)
            * self.preview_duck_gain
            * self.music_preview_blend
    }

    fn voice_output_gain(&self) -> f32 {
        self.settings.voice_gain(
            self.voice_id.as_deref().map(voice_actor).unwrap_or(18),
            self.focused,
        )
    }

    fn preview_output_gain(&self) -> f32 {
        self.settings.voice_gain(
            self.preview_id.as_deref().map(voice_actor).unwrap_or(18),
            self.focused,
        )
    }

    fn choice_hover_gain(&self) -> f32 {
        0.45 * self.settings.bus_gain(AudioBus::System, self.focused)
    }

    fn refresh_mix(&self) {
        if let Some((_, player)) = &self.album {
            player.set_volume(self.album_output_gain());
        }
        for track in &self.ambient {
            if let Some(player) = &track.player {
                player.set_volume(
                    track.gain * self.settings.bus_gain(AudioBus::Effects, self.focused),
                );
            }
        }
        for effect in &self.effects {
            if let Some(p) = &effect.player {
                p.set_volume(self.settings.bus_gain(AudioBus::Effects, self.focused));
            }
        }
        if let Some(player) = &self.music {
            player.set_volume(self.music_output_gain());
        }
        if let Some((old, gain)) = &self.outgoing {
            old.set_volume(self.score_bus_gain() * gain * (1. - self.switch_gain));
        }
        if let Some(player) = &self.voice {
            player.set_volume(self.voice_output_gain());
        }
        if let Some(player) = &self.preview_music {
            player.set_volume(self.preview_music_gain());
        }
        if let Some(player) = &self.preview {
            player.set_volume(self.preview_output_gain());
        }
        if let Some(player) = &self.nature {
            player.set_volume(0.035 * self.settings.bus_gain(AudioBus::Effects, self.focused));
        }
        if let Some(player) = &self.title_select {
            player.set_volume(self.settings.bus_gain(AudioBus::System, self.focused));
        }
        if let Some(player) = &self.choice_hover {
            player.set_volume(self.choice_hover_gain());
        }
    }
}

/// Headless verification uses the same source selection, decoding and seek code as gameplay.
pub(crate) fn check_original_audio() -> anyhow::Result<()> {
    anyhow::ensure!(
        sources::current().original_only(),
        "原版检查需要强制原版读取模式"
    );
    let configured = sources::current();
    let provider = configured
        .original()?
        .context("请同时提供 --original-audio 原版目录")?;
    let mut music_count = 0;
    for spec in music::specifications() {
        let bytes = music_bytes(&spec.theme);
        let loop_sample = if spec.resource != "OP00" {
            let offset = 44 + spec.loop_frame * usize::from(spec.channels) * 2;
            let value: [u8; 2] = bytes
                .get(offset..offset + 2)
                .context("Original BGM loop sample missing")?
                .try_into()?;
            // Horizon stores i16 PCM and reads it back over 32767.
            Some(
                f32::from(i16::from_le_bytes(value))
                    / if cfg!(target_os = "horizon") {
                        32767.
                    } else {
                        32768.
                    },
            )
        } else {
            None
        };
        let mut decoded = MusicSource::decode(bytes, spec)?;
        if let Some(expected) = loop_sample {
            let mut looped = decoded.clone();
            let ns = ((spec.end_frame - spec.start_frame) as u128 * 1_000_000_000)
                .div_ceil(u128::from(spec.sample_rate));
            looped.try_seek(std::time::Duration::from_nanos(u64::try_from(ns)?))?;
            anyhow::ensure!(
                looped
                    .next()
                    .is_some_and(|sample| (sample - expected).abs() < 0.000001),
                "Original BGM loop boundary differs: {}",
                spec.resource
            );
        }
        anyhow::ensure!(
            decoded.next().is_some(),
            "Empty original music: {}",
            spec.resource
        );
        decoded.try_seek(std::time::Duration::from_secs(20))?;
        anyhow::ensure!(
            decoded.next().is_some(),
            "Original music seek failed: {}",
            spec.resource
        );
        music_count += 1;
    }
    println!(
        "original_audio music_tracks={music_count} catalog_frames_channels_rates=verified loop_boundary=verified seek=verified"
    );
    use sha2::Digest;
    let provenance: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../assets/audio/provenance.json"))?;
    let hashes: std::collections::HashMap<_, _> = provenance
        .iter()
        .filter_map(|v| Some((v["output"].as_str()?, v["sha256"].as_str()?)))
        .collect();
    for id in VOICE_IDS {
        let actual = provider.voice(id)?;
        let path = format!("assets/audio/voice-{id}.ogg");
        anyhow::ensure!(
            format!("{:x}", sha2::Sha256::digest(&actual))
                == *hashes
                    .get(path.as_str())
                    .context("Missing voice hash metadata")?,
            "Original voice mapping differs: {id}"
        );
    }
    let mut effects_count = 0;
    for id in EFFECT_IDS {
        let actual = provider.effect(id)?;
        let path = format!("assets/audio/effect-{id}.wav");
        anyhow::ensure!(
            format!("{:x}", sha2::Sha256::digest(&actual))
                == *hashes
                    .get(path.as_str())
                    .context("Missing effect hash metadata")?,
            "Original effect mapping differs: {id}"
        );
        effects_count += 1;
    }
    println!(
        "original_audio voice_bindings={} effect_bindings={effects_count} manifest_hashes=verified",
        VOICE_IDS.len()
    );
    let mut ids: Vec<_> = (0..VOICE_CHARACTERS.len())
        .filter_map(voice_preview_id)
        .collect();
    ids.extend(
        VOICE_IDS
            .iter()
            .step_by((VOICE_IDS.len() / 16).max(1))
            .copied(),
    );
    ids.extend(["041400260", "680003660", "680303860", "800000760"]);
    ids.sort_unstable();
    ids.dedup();
    for id in &ids {
        let data = voice_data(id).ok_or_else(|| anyhow::anyhow!("Original voice missing: {id}"))?;
        let mut source = decode_audio(data)?;
        anyhow::ensure!(source.next().is_some(), "Empty original voice: {id}");
        source.try_seek(std::time::Duration::ZERO)?;
        anyhow::ensure!(
            source.next().is_some(),
            "Original voice rewind failed: {id}"
        );
    }
    for id in ["TRET", "S00", "SIZEN", "FOOTSTEP", "SWING"] {
        let data =
            effect_data(id).ok_or_else(|| anyhow::anyhow!("Original effect missing: {id}"))?;
        let mut source = decode_audio(data)?;
        anyhow::ensure!(source.next().is_some(), "Empty original effect: {id}");
    }
    println!(
        "original_audio voice_samples={} effects=5 decoding=verified rewind=verified",
        ids.len()
    );
    check_audio_playback()?;
    println!("original_audio result=passed embedded_original_fallback=disabled");
    Ok(())
}

pub(crate) fn configure_sources(
    original: Option<std::path::PathBuf>,
    force_original: bool,
) -> anyhow::Result<()> {
    sources::configure(original, force_original)?;
    Ok(())
}

/// Short, bounded player check; it exercises the normal source priority by default.
pub(crate) fn check_audio_playback() -> anyhow::Result<()> {
    let mut audio = Audio::new();
    anyhow::ensure!(audio.available(), "音频输出设备不可用，无法完成播放验证");
    audio.restore_music("title", 0, true);
    audio.play_effect("S00", 0);
    audio.play_voice(Some("041400260"));
    anyhow::ensure!(audio.nature.is_some(), "Ambience source did not load");
    let effect = audio
        .effects
        .iter()
        .find(|track| track.channel == 0)
        .and_then(|track| track.player.as_ref());
    let players = [
        ("BGM", audio.music.as_ref().context("BGM player missing")?),
        (
            "Voice",
            audio.voice.as_ref().context("Voice player missing")?,
        ),
        ("Effect", effect.context("Effect player missing")?),
    ];
    // The first mixer callback may be delayed by the output buffer, especially on cold start.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while let Some((name, _)) = players.iter().find(|(_, p)| p.get_pos().as_millis() == 0) {
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "{name} player did not advance within 3 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for track in audio
        .diagnostics()
        .iter()
        .filter(|t| matches!(t.channel, "bgm" | "voice" | "pcm0" | "ambience"))
    {
        println!(
            "audio_check channel={} id={} source={} state={} position_ms={}",
            track.channel,
            track.id,
            track.source_path(),
            track.state,
            track.position_ms
        );
    }
    println!("audio_check result=passed");
    Ok(())
}

// Normal play prefers real local files; original archives are opened only on demand.
// Verification can force original-only reads.
fn music_bytes(theme: &str) -> Cow<'static, [u8]> {
    if theme == TV_ENDING {
        // This independent soundtrack never goes through the player's game directory.
        return Cow::Borrowed(
            clannad_remake::assets::music_bytes(TV_ENDING).expect("bundled TV ending soundtrack"),
        );
    }
    let (kind, id) = ("music", music::specification(theme).resource.as_str());
    load_music(&sources::current(), theme).unwrap_or_else(|error| {
        if theme != "OP00" {
            eprintln!("Music load failed: resource={theme} error={error}");
        }
        sources::failed(kind, id, &error);
        Cow::Borrowed(&[])
    })
}

/// Decode one score theme honouring the same source priority as
/// `load_music`: expansion-book bytes first, then a local file, then the
/// original game. On the Switch the original NWA goes straight to i16
/// PCM for `MusicSource`, skipping the WAV materialisation and rodio
/// re-decode the byte path paid on every scene switch; OP00 keeps the
/// byte path (its source is the movie soundtrack, not an NWA).
fn decode_score(
    source: &sources::Sources,
    theme: &str,
    cancelled: &dyn Fn() -> bool,
) -> anyhow::Result<MusicSource> {
    let spec = music::specification(theme);
    if let Some(bytes) = clannad_remake::content::active().and_then(|c| c.music(theme)) {
        return MusicSource::decode_until(bytes, spec, cancelled);
    }
    #[cfg(target_os = "horizon")]
    if theme != "OP00"
        && let Some((channels, rate, pcm)) =
            source.original_music_pcm(&spec.resource, &spec.asset, cancelled)?
    {
        return MusicSource::from_pcm_i16(pcm, channels, rate, spec);
    }
    let bytes = load_music(source, theme)?;
    MusicSource::decode_until(bytes, spec, cancelled)
}

fn load_music(source: &sources::Sources, theme: &str) -> std::io::Result<Cow<'static, [u8]>> {
    if let Some(bytes) = clannad_remake::content::active().and_then(|c| c.music(theme)) {
        return Ok(Cow::Borrowed(bytes));
    }
    let spec = music::specification(theme);
    source.load(
        "music",
        &spec.resource,
        std::slice::from_ref(&spec.asset),
        None,
        |provider| {
            if theme == "OP00" {
                provider.opening_soundtrack()
            } else {
                provider.music(&spec.resource)
            }
        },
    )
}

pub(crate) fn voice_available(id: &str) -> std::io::Result<bool> {
    if let Some(book) = clannad_remake::content::active() {
        return Ok(book.has_voice(id));
    }
    sources::current().contains(
        "voice",
        &[format!("assets/audio/voice-{id}.ogg")],
        false,
        |provider| provider.contains_voice(id),
    )
}

fn generated_sound_data() -> Option<Cow<'static, [u8]>> {
    sources::current()
        .load(
            "generated",
            "MENU_HOVER",
            &["assets/audio/menu-hover.wav".into()],
        Some(include_bytes!("../assets/audio/menu-hover.wav")),
            |_| {
                Err(std::io::Error::other(
                    "Self-authored menu sound is not an original-game resource",
                ))
            },
        )
        .map_err(|error| eprintln!("Menu hover load failed: {error}"))
        .ok()
}

fn voice_data(id: &str) -> Option<Cow<'static, [u8]>> {
    if let Some(book) = clannad_remake::content::active() {
        return book.voice(id).map(Cow::Owned);
    }
    sources::current()
        .load(
            "voice",
            id,
            &[format!("assets/audio/voice-{id}.ogg")],
            None,
            |provider| provider.voice(id),
        )
        .map_err(|error| {
            eprintln!("Voice load failed: clip={id} error={error}");
            sources::failed("voice", id, &error);
        })
        .ok()
}

fn effect_paths(id: &str) -> Vec<String> {
    let mut paths = Vec::new();
    match id {
        "TRET" => paths.push("assets/audio/title-select.wav".into()),
        "S00" => paths.push("assets/audio/choice-hover.wav".into()),
        "SIZEN" => paths.push("assets/audio/nature.wav".into()),
        "FOOTSTEP" => paths.push("assets/audio/footstep.wav".into()),
        _ => {}
    }
    paths.push(format!("assets/audio/effect-{id}.wav"));
    paths
}

fn effect_data(id: &str) -> Option<Cow<'static, [u8]>> {
    if let Some(data) = clannad_remake::content::active().and_then(|book| book.effect(id)) {
        return Some(Cow::Borrowed(data));
    }
    sources::current()
        .load("effect", id, &effect_paths(id), None, |provider| {
            provider.effect(id)
        })
        .map_err(|error| {
            eprintln!("Effect load failed: resource={id} error={error}");
            sources::failed("effect", id, &error);
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires CLANNAD_TEST_ORIGINAL, an audio device and an isolated process"]
    fn verify_installed_audio_and_playback() -> anyhow::Result<()> {
        let root =
            std::env::var_os("CLANNAD_TEST_ORIGINAL").context("missing CLANNAD_TEST_ORIGINAL")?;
        configure_sources(Some(root.into()), true)?;
        check_original_audio()
    }

    #[test]
    #[ignore = "requires local original-audio fixtures"]
    fn hover_clip_is_short_and_obeys_system_master_and_focus_mutes() {
        let source = Decoder::try_from(Cursor::new(
            std::fs::read("assets/audio/choice-hover.wav").expect("local original effect fixture"),
        ))
        .unwrap();
        let duration = source.total_duration().unwrap().as_millis();
        assert!((80..=110).contains(&duration));
        assert!(source.into_iter().any(|sample| sample.abs() > 0.01));
        let menu = Decoder::try_from(Cursor::new(
            include_bytes!("../assets/audio/menu-hover.wav").as_slice(),
        ))
        .unwrap();
        assert_eq!(menu.total_duration().unwrap().as_millis(), 160);
        assert!(menu.into_iter().any(|sample| sample.abs() > 0.01));
        let mut audio = Audio::inactive();
        let mut settings = AudioSettings::default();
        settings.volumes[0] = 0.5;
        settings.volumes[AudioBus::System.index()] = 0.8;
        settings.enabled[AudioBus::Effects.index()] = false;
        settings.mute_unfocused = true;
        audio.apply_settings(&settings);
        assert!((audio.choice_hover_gain() - 0.18).abs() < 0.0001);
        audio.set_focused(false);
        assert_eq!(audio.choice_hover_gain(), 0.);
        audio.set_focused(true);
        settings.enabled[AudioBus::System.index()] = false;
        audio.apply_settings(&settings);
        assert_eq!(audio.choice_hover_gain(), 0.);
        settings.enabled[AudioBus::System.index()] = true;
        settings.enabled[AudioBus::Master.index()] = false;
        audio.apply_settings(&settings);
        assert_eq!(audio.choice_hover_gain(), 0.);
    }

    #[test]
    fn settings_preview_preserves_story_identity_and_uses_its_own_actor_gain() {
        let mut audio = Audio::inactive();
        audio.play_voice(Some("000"));
        audio.pause_scene_audio();
        let story_id = audio.voice_id.clone();
        audio.preview_voice(6);
        assert_eq!(audio.voice_id, story_id);
        assert_eq!(audio.preview_id.as_deref().map(voice_actor), Some(6));
        let mut settings = AudioSettings::default();
        settings.character_enabled[6] = false;
        audio.apply_settings(&settings);
        assert_eq!(audio.preview_output_gain(), 0.);
        assert_eq!(audio.voice_output_gain(), 0.9);
        audio.preview_voice(17); // April 19 adds Botan's original voice.
        assert_eq!(audio.preview_id.as_deref().map(voice_actor), Some(17));
        assert_eq!(audio.voice_id, story_id);
        assert_eq!(audio.preview_output_gain(), 0.9);
        settings.character_enabled[17] = false;
        audio.apply_settings(&settings);
        assert_eq!(audio.preview_output_gain(), 0.);
        let previous_preview = audio.preview_id.clone();
        audio.preview_voice(usize::MAX);
        assert_eq!(audio.preview_id, previous_preview);
        audio.stop_preview();
        assert_eq!(audio.preview_id, None);
        assert_eq!(audio.voice_id, story_id);
    }

    #[test]
    fn score_switch_preserves_script_volume_and_never_overlaps_movie_audio() {
        let mut audio = Audio::inactive();
        audio.start_score("town", 0, true, 0.8);
        let (player, _out) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        audio.music = Some(player);
        audio.start_score("nagisa", 0, true, 0.5);
        let bus = audio.score_bus_gain();
        assert_eq!(audio.music_output_gain(), 0.);
        audio.update_mix(50, MusicContext::Scene);
        assert_eq!(audio.music_output_gain(), bus * 0.25);
        assert_eq!(audio.outgoing.as_ref().unwrap().0.volume(), bus * 0.4);
        audio.settings.mute_unfocused = true;
        audio.set_focused(false);
        assert_eq!(audio.outgoing.as_ref().unwrap().0.volume(), 0.);
        audio.set_focused(true);
        audio.update_mix(50, MusicContext::Scene);
        assert!(audio.outgoing.is_none());
        assert_eq!(audio.music_output_gain(), bus * 0.5);
        let (player, _out) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        audio.music = Some(player);
        audio.start_score("OP00", 500, false, 0.75);
        assert!(audio.outgoing.is_none());
        assert_eq!(audio.switch_gain, 1.);
    }

    #[test]
    fn audible_score_ducks_while_the_next_track_decodes() {
        let mut audio = Audio::inactive();
        audio.start_score("town", 0, true, 0.8);
        let (player, _out) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        audio.music = Some(player);
        let bus = audio.score_bus_gain();
        // The replacement is still decoding: the audible track sinks
        // towards the duck level over 250 ms instead of staying full.
        audio.score_loader.busy_for_test("nagisa");
        audio.update_mix(125, MusicContext::Scene);
        let halfway = bus * 0.8 * (1. + MUSIC_DUCK_GAIN) / 2.;
        assert!((audio.music.as_ref().unwrap().volume() - halfway).abs() < 0.0001);
        audio.update_mix(125, MusicContext::Scene);
        let ducked = bus * 0.8 * MUSIC_DUCK_GAIN;
        assert!((audio.music.as_ref().unwrap().volume() - ducked).abs() < 0.0001);
        // Decode finished: the crossfade runs from the ducked level and
        // the incoming track is not ducked.
        audio.score_loader.cancel();
        audio.begin_switch("nagisa", 0.5);
        assert_eq!(audio.pending_duck, 1.);
        audio.update_mix(50, MusicContext::Scene);
        assert!((audio.outgoing.as_ref().unwrap().0.volume() - ducked / 2.).abs() < 0.0001);
        assert_eq!(audio.music_output_gain(), bus * 0.25);
        audio.update_mix(50, MusicContext::Scene);
        assert!(audio.outgoing.is_none());
        // A cancelled cue lets the audible track recover at the same rate.
        audio.score_loader.busy_for_test("town");
        audio.update_mix(250, MusicContext::Scene);
        assert_eq!(audio.pending_duck, MUSIC_DUCK_GAIN);
        audio.cancel_pending_score();
        audio.update_mix(125, MusicContext::Scene);
        assert!((audio.pending_duck - (1. + MUSIC_DUCK_GAIN) / 2.).abs() < 0.0001);
        audio.update_mix(125, MusicContext::Scene);
        assert_eq!(audio.pending_duck, 1.);
    }

    #[test]
    fn pcm_budget_skips_tracks_a_player_still_holds() {
        let mut audio = Audio::inactive();
        let each = (MUSIC_CACHE_MAX_TRACK_BYTES - (4 << 20)) as usize / 2;
        let outgoing = MusicSource::test_source(each);
        audio.cache_music("town", outgoing.clone());
        audio.cache_music("nagisa", MusicSource::test_source(each));
        // Over budget, but dropping "town" would free nothing while its Player lives.
        assert!(audio.retained_pcm_bytes() > MUSIC_PCM_BUDGET);
        assert_eq!(audio.decoded_music.len(), 2);
        drop(outgoing);
        audio.cache_music("nagisa", MusicSource::test_source(each));
        assert_eq!(audio.decoded_music.len(), 1);
    }

    #[test]
    fn decoded_music_keeps_two_tracks_unless_one_is_large() {
        let mut audio = Audio::inactive();
        audio.cache_music("town", MusicSource::test_source(1000));
        audio.cache_music("nagisa", MusicSource::test_source(1000));
        assert!(audio.cached_music("town").is_some());
        assert!(audio.cached_music("nagisa").is_some());
        assert_eq!(audio.retained_pcm_bytes(), 4000);
        audio.cache_music("fantasy", MusicSource::test_source(1000));
        assert!(audio.cached_music("town").is_none());
        assert!(audio.cached_music("fantasy").is_some());
        // Re-caching a retained track refreshes it instead of duplicating.
        audio.cache_music("nagisa", MusicSource::test_source(1000));
        assert_eq!(audio.decoded_music.len(), 2);
        // One track over the cap is retained alone, in either position.
        let big = (MUSIC_CACHE_MAX_TRACK_BYTES / 2 + 1) as usize;
        audio.cache_music("title", MusicSource::test_source(big));
        assert_eq!(audio.decoded_music.len(), 1);
        assert!(audio.cached_music("title").is_some());
        audio.cache_music("town", MusicSource::test_source(1000));
        assert_eq!(audio.decoded_music.len(), 1);
        assert!(audio.cached_music("town").is_some());
        audio.stop_music();
        assert!(audio.decoded_music.is_empty());
        assert_eq!(audio.retained_pcm_bytes(), 0);
    }

    #[test]
    fn preview_loads_are_cancellable_while_pending() {
        let mut audio = Audio::inactive();
        audio.toggle_preview_mix(PreviewMix::Voice);
        // Still loading (poll only runs from update_mix): counts as active,
        // so toggling the same mode cancels instead of restarting.
        assert_eq!(audio.active_preview_mix(), Some(PreviewMix::Voice));
        let id = audio.preview_id.clone().unwrap();
        assert!(audio.previewing_clip(&id));
        audio.toggle_preview_mix(PreviewMix::Voice);
        assert_eq!(audio.active_preview_mix(), None);
        assert_eq!(audio.preview_id, None);
        assert!(!audio.previewing_clip(&id));
        audio.preview_clip(&id);
        assert!(audio.previewing_clip(&id));
        audio.stop_preview();
        assert!(!audio.previewing_clip(&id));
        assert!(audio.preview_pending.is_none());
    }

    #[test]
    fn failed_album_switch_stops_the_previous_track() {
        let mut audio = Audio::inactive();
        let (player, _out) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        audio.album = Some(("town", player));
        let (tx, result) = mpsc::channel();
        tx.send(Err(anyhow::anyhow!("boom"))).unwrap();
        audio.album_pending = Some(AlbumPending {
            theme: "nagisa",
            _live: Arc::new(()),
            result,
            paused: false,
            seek_ms: None,
        });
        audio.poll_album();
        assert!(audio.album.is_none());
        assert_eq!(audio.album_status(), None);
        assert_eq!(audio.take_album_error().map(|(t, _)| t), Some("nagisa"));
    }

    #[test]
    fn album_pending_keeps_pause_and_seek_until_the_track_lands() {
        let mut audio = Audio::inactive();
        let (player, _out) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        audio.album = Some(("town", player));
        let (tx, result) = mpsc::channel();
        std::mem::forget(tx);
        audio.album_pending = Some(AlbumPending {
            theme: "nagisa",
            _live: Arc::new(()),
            result,
            paused: false,
            seek_ms: None,
        });
        // Status reports the pending track, not the one still playing.
        assert_eq!(audio.album_status(), Some(("nagisa", 0, true, false)));
        audio.album_toggle();
        assert_eq!(audio.album_status(), Some(("nagisa", 0, false, false)));
        audio.album_seek(1234).unwrap();
        assert_eq!(audio.album_status(), Some(("nagisa", 1234, false, false)));
        assert_eq!(audio.take_album_error(), None);
        audio.album_error = Some(("nagisa", "boom".into()));
        assert_eq!(
            audio.take_album_error(),
            Some(("nagisa", "boom".to_string()))
        );
        audio.leave_album();
        assert!(audio.album_pending.is_none() && audio.album.is_none());
    }

    #[test]
    fn title_switch_does_not_raise_a_fading_story_track() {
        let mut audio = Audio::inactive();
        audio.start_score("town", 0, true, 0.2);
        let (player, _out) = Player::new();
        player.append(rodio::source::SineWave::new(440.));
        audio.music = Some(player);
        audio.set_theme("title");
        audio.update_mix(50, MusicContext::Scene);
        assert_eq!(
            audio.outgoing.as_ref().unwrap().0.volume(),
            audio.score_bus_gain() * 0.1
        );
        assert_eq!(audio.music_output_gain(), audio.score_bus_gain() * 0.5);
    }

    #[test]
    #[ignore = "requires local music fixtures and an audio output device"]
    fn live_score_handoff_keeps_playing_until_the_requested_track_is_ready() {
        use std::time::{Duration, Instant};
        fn wait_for_progress(player: &Player) -> Duration {
            let before = player.get_pos();
            let deadline = Instant::now() + Duration::from_secs(5);
            while player.get_pos() <= before {
                assert!(Instant::now() < deadline, "music playback did not advance");
                std::thread::sleep(Duration::from_millis(10));
            }
            player.get_pos()
        }
        let mut audio = Audio::new();
        assert!(audio.available());
        audio.restore_music("title", 0, true);
        let first = wait_for_progress(audio.music.as_ref().unwrap());
        audio.start_score("town", 0, true, 0.8);
        audio.cancel_pending_score();
        audio.start_score("nagisa", 3000, true, 0.7);
        audio.set_music_gain(0.6);
        let deadline = Instant::now() + Duration::from_secs(15);
        while audio.score_loader.busy() {
            assert_eq!(audio.theme, "title");
            assert_eq!(audio.music_gain, 1.);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
            audio.update_mix(10, MusicContext::Scene);
        }
        assert_eq!(audio.theme, "nagisa");
        assert_eq!(audio.music_gain, 0.6);
        assert!(audio.outgoing.as_ref().unwrap().0.get_pos() >= first);
        assert_eq!(audio.switch_gain, 0.);
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(10));
            audio.update_mix(10, MusicContext::Scene);
        }
        assert!(audio.outgoing.is_none());
        let player = audio.music.as_ref().unwrap();
        assert!(!player.empty() && player.volume() > 0.);
        audio.pause_scene_audio();
        audio.update_mix(250, MusicContext::Pause);
        wait_for_progress(audio.music.as_ref().unwrap());
        audio.resume_scene_audio();
        audio.update_mix(250, MusicContext::Scene);
        audio.stop_music();
        assert!(audio.music.is_none() && audio.outgoing.is_none());
    }

    #[test]
    fn scene_pause_freezes_movies_and_keeps_other_music_audible() {
        for theme in music::specifications()
            .iter()
            .map(|track| track.theme.as_str())
            .chain(std::iter::once(TV_ENDING))
        {
            let mut audio = Audio::inactive();
            audio.restore_music(theme, 0, !matches!(theme, "OP00" | TV_ENDING));
            let (player, _output) = Player::new();
            player.append(
                rodio::source::SineWave::new(440.).take_duration(std::time::Duration::from_secs(1)),
            );
            audio.music = Some(player);

            audio.pause_scene_audio();
            audio.update_mix(250, MusicContext::Pause);
            let player = audio.music.as_ref().unwrap();
            assert!(!player.empty(), "{theme}");
            assert_eq!(
                player.is_paused(),
                matches!(theme, "OP00" | TV_ENDING),
                "{theme}"
            );
            assert!(player.volume() > 0., "{theme}");

            audio.resume_scene_audio();
            assert!(!audio.music.as_ref().unwrap().is_paused(), "{theme}");
        }
    }

    #[test]
    fn opening_movie_and_story_music_follow_independent_volume_controls() {
        let mut audio = Audio::inactive();
        let mut settings = AudioSettings::default();
        settings.volumes[AudioBus::Master.index()] = 0.5;
        settings.volumes[AudioBus::Music.index()] = 0.;
        settings.volumes[AudioBus::Movie.index()] = 0.75;
        settings.mute_unfocused = true;
        audio.restore_music("OP00", 8000, false);
        let (player, _output) = Player::new();
        audio.music = Some(player);
        audio.apply_settings(&settings);
        assert_eq!(audio.music.as_ref().unwrap().volume(), 0.375);
        audio.set_focused(false);
        assert_eq!(audio.music.as_ref().unwrap().volume(), 0.);
        audio.set_focused(true);
        settings.enabled[AudioBus::Movie.index()] = false;
        settings.volumes[AudioBus::Music.index()] = 0.5;
        audio.apply_settings(&settings);
        assert_eq!(audio.music.as_ref().unwrap().volume(), 0.);
        audio.set_theme("town");
        assert_eq!(audio.music_output_gain(), 0.25);
    }

    #[test]
    fn live_settings_share_bus_levels_and_focus_mute() {
        let mut audio = Audio::inactive();
        let mut settings = AudioSettings::default();
        settings.volumes[0] = 0.5;
        settings.volumes[1] = 0.4;
        settings.mute_unfocused = true;
        audio.apply_settings(&settings);
        assert_eq!(audio.settings.volumes[1], 0.4);
        assert_eq!(audio.music_output_gain(), 0.2);
        audio.set_focused(false);
        assert_eq!(audio.music_output_gain(), 0.);
        audio.set_focused(true);
        settings.volumes[1] = 0.2;
        settings.volumes[2] = 0.6;
        audio.apply_settings(&settings);
        assert_eq!(audio.settings.volumes[1], 0.2);
        assert_eq!(audio.settings.volumes[2], 0.6);
        assert_eq!(audio.music_output_gain(), 0.1);
        audio.duck_gain = 0.5;
        audio.update_mix(90, MusicContext::Scene);
        assert_eq!(audio.duck_gain, 1.);
        assert_eq!(audio.music_output_gain(), 0.1);
    }
    #[test]
    #[ignore = "requires local original-audio fixtures"]
    fn april27_added_voice_clips_decode_to_audio_samples() {
        let score: serde_json::Value =
            serde_json::from_str(include_str!("../assets/direction/opening.json")).unwrap();
        let clips: std::collections::HashSet<_> = score["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| {
                let file = s["source"]["file"].as_str().unwrap();
                s["kind"] == "voice"
                    && (["seen1427.ss", "seen4427.ss", "seen6427.ss", "seen6727.ss"]
                        .contains(&file)
                        || (file == "seen7400.ss"
                            && (5488..=8116).contains(&s["source"]["line"].as_u64().unwrap())))
            })
            .map(|s| s["clip_id"].as_str().unwrap())
            .collect();
        assert_eq!(clips.len(), 1135);
        for id in clips {
            let bytes = std::fs::read(format!("assets/audio/voice-{id}.ogg"))
                .expect("local original voice fixture");
            let mut decoder = Decoder::try_from(Cursor::new(bytes)).unwrap();
            assert!(decoder.next().is_some(), "empty voice {id}");
        }
    }

    #[test]
    #[ignore = "requires a complete local original-audio fixture"]
    fn every_retained_voice_clip_decodes_to_audio_samples() {
        let story =
            clannad_remake::story::Engine::parse(include_str!("../assets/story/opening.json"))
                .unwrap();
        let score: serde_json::Value =
            serde_json::from_str(include_str!("../assets/direction/opening.json")).unwrap();
        // A message can have different voices in conditional branches. Its
        // static text entry retains only one; execution uses the score's clip.
        let mut clips: std::collections::HashSet<&str> = story
            .story
            .nodes
            .iter()
            .filter_map(|n| n.voice.as_deref())
            .collect();
        clips.extend(
            score["steps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["kind"] == "voice")
                .map(|s| s["clip_id"].as_str().unwrap()),
        );
        assert_eq!(clips.len(), VOICE_IDS.len());
        for id in clips {
            let data = std::fs::read(format!("assets/audio/voice-{id}.ogg"))
                .expect("local original voice fixture");
            let mut decoder = Decoder::try_from(Cursor::new(data)).unwrap();
            assert!(decoder.next().is_some(), "empty voice {id}");
        }
    }

    #[test]
    #[ignore = "requires a complete local original-audio fixture"]
    fn every_opening_music_track_decodes_to_audio_samples() {
        for data in [
            std::fs::read("assets/audio/fantasy.ogg").expect("local original music fixture"),
            std::fs::read("assets/audio/town.ogg").expect("local original music fixture"),
            std::fs::read("assets/audio/nagisa.ogg").expect("local original music fixture"),
        ] {
            assert!(
                Decoder::try_from(Cursor::new(data))
                    .unwrap()
                    .next()
                    .is_some()
            );
        }
    }

    #[test]
    #[ignore = "requires a complete local original-audio fixture"]
    fn every_retained_music_track_keeps_the_original_pcm_timebase_and_loop_point() {
        assert!(!music::specifications().is_empty());
        for spec in music::specifications() {
            // This fully decodes each OGG and rejects changed frame counts,
            // channels or sample rates before using the original NWA ranges.
            let mut source = MusicSource::decode(music_bytes(&spec.theme), spec).unwrap();
            assert!(spec.asset.starts_with("assets/audio/"));
            let channels = usize::from(spec.channels);
            // Seek to the first exact whole millisecond after the initial end,
            // then verify the frame mapping against a fresh linear decoder.
            let elapsed_ms =
                (spec.end_frame - spec.start_frame) as u64 * 1000 / u64::from(spec.sample_rate) + 1;
            let elapsed_frame =
                (u128::from(elapsed_ms) * u128::from(spec.sample_rate) / 1000) as usize;
            let extra = elapsed_frame - (spec.end_frame - spec.start_frame);
            let expected = Decoder::try_from(Cursor::new(music_bytes(&spec.theme)))
                .unwrap()
                .skip((spec.loop_frame + extra) * channels)
                .take(128)
                .collect::<Vec<_>>();
            source
                .try_seek(std::time::Duration::from_millis(elapsed_ms))
                .unwrap();
            assert_eq!(
                source.by_ref().take(128).collect::<Vec<_>>(),
                expected,
                "{}",
                spec.resource
            );
            // Returning to time zero restores the intro as well.
            source.try_seek(std::time::Duration::ZERO).unwrap();
            let expected_intro = Decoder::try_from(Cursor::new(music_bytes(&spec.theme)))
                .unwrap()
                .take(128)
                .collect::<Vec<_>>();
            assert_eq!(source.take(128).collect::<Vec<_>>(), expected_intro);
        }
    }
}
