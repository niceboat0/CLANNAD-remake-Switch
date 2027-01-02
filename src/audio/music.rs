//! Original BGM ranges use PCM frames, with a separate first pass and loop.
//!
//! Decode one retained track into memory so loop boundaries and seeking do not
//! depend on a codec's approximate packet seek. `Audio` retains the two most
//! recent decoded tracks; cloning a source for a restore shares the PCM allocation.
use anyhow::{Result, ensure};
use rodio::{ChannelCount, Decoder, SampleRate, Source, source::SeekError};
use serde::Deserialize;
use std::{
    io::Cursor,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub(crate) use clannad_remake::content::MusicSpec;

pub(super) fn specifications() -> &'static [MusicSpec] {
    #[derive(Deserialize)]
    struct Catalog {
        tracks: Vec<MusicSpec>,
    }
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    &CATALOG
        .get_or_init(|| {
            serde_json::from_str(include_str!("../../assets/audio/music-loops.json"))
                .expect("embedded BGM frame catalog")
        })
        .tracks
}

pub(super) fn specification(theme: &str) -> &'static MusicSpec {
    if let Some(book)=clannad_remake::content::active() && book.music_key(theme).is_some() {
        return book_tracks().iter().find(|s|s.theme==theme).expect("verified After music");
    }
    specifications()
        .iter()
        .find(|s| s.theme == theme)
        .expect("bound music theme")
}

pub(crate) fn book_tracks() -> &'static [MusicSpec] {
    clannad_remake::content::installed().map_or(&[], |book| &book.tracks)
}

#[derive(Clone)]
pub(super) struct MusicSource {
    pcm: Arc<MusicPcm>,
    /// Interleaved scalar offset, always within the original source's range.
    cursor: usize,
    looping: bool,
}

/// One decoded track. Desktop keeps `f32` (the tests compare those samples). The Switch stores
/// `i16`: a long BGM is 80–170 MiB as `f32` and half of that as 16-bit, which is the source
/// width. At most two tracks are retained (`Audio::decoded_music`).
enum PcmBuf {
    F32(Vec<f32>),
    #[cfg_attr(not(any(test, target_os = "horizon")), allow(dead_code))]
    I16(Vec<i16>),
}

struct MusicPcm {
    samples: PcmBuf,
    channels: ChannelCount,
    sample_rate: SampleRate,
    start: usize,
    end: usize,
    loop_start: usize,
}

impl PcmBuf {
    fn len(&self) -> usize {
        match self {
            Self::F32(samples) => samples.len(),
            Self::I16(samples) => samples.len(),
        }
    }
    fn get(&self, index: usize) -> f32 {
        match self {
            Self::F32(samples) => samples[index],
            // 32767, not 32768, so a full-scale sample round-trips inside the f32 range rodio mixes.
            Self::I16(samples) => f32::from(samples[index]) * (1.0 / 32767.0),
        }
    }
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    fn bytes(&self) -> u64 {
        match self {
            Self::F32(samples) => samples.len() as u64 * 4,
            Self::I16(samples) => samples.len() as u64 * 2,
        }
    }
}

#[cfg_attr(not(any(test, target_os = "horizon")), allow(dead_code))]
fn quantize(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

impl MusicSource {
    pub(super) fn decode(bytes: impl AsRef<[u8]> + Send + Sync + 'static, spec: &MusicSpec) -> Result<Self> {
        Self::decode_until(bytes, spec, || false)
    }

    pub(super) fn decode_until(
        bytes: impl AsRef<[u8]> + Send + Sync + 'static,
        spec: &MusicSpec,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        ensure!(!cancelled(), "配乐已切换");
        let expected = spec
            .frame_count
            .checked_mul(usize::from(spec.channels))
            .ok_or_else(|| anyhow::anyhow!("{} PCM length overflow", spec.resource))?;
        // Original-game BGM reaches here as a WAV wrapping the NWA PCM
        // (original provider, or a converted .wav local file). Take the PCM
        // straight out instead of paying a second decode through rodio;
        // anything that is not exactly the catalogued PCM16 stream falls
        // through to the codec path below.
        if let Some(source) = wav_pcm16(bytes.as_ref(), spec, expected, &cancelled) {
            return source;
        }
        let byte_len = bytes.as_ref().len() as u64;
        let mut decoder = Decoder::builder()
            .with_data(Cursor::new(bytes))
            .with_byte_len(byte_len)
            .with_seekable(true)
            .with_gapless(true)
            .build()?;
        ensure!(
            decoder.channels().get() == spec.channels,
            "{} channel count changed",
            spec.resource
        );
        ensure!(
            decoder.sample_rate().get() == spec.sample_rate,
            "{} sample rate changed",
            spec.resource
        );
        // The Switch: pack straight into i16 so the f32 expansion never
        // exists, checking cancellation between blocks.
        const BLOCK: usize = 32 * 1024;
        #[cfg(target_os = "horizon")]
        let samples = {
            let mut samples = Vec::with_capacity(expected);
            loop {
                ensure!(!cancelled(), "配乐已切换");
                let before = samples.len();
                samples.extend(decoder.by_ref().take(BLOCK).map(quantize));
                if samples.len() - before < BLOCK { break; }
            }
            ensure!(samples.len() == expected, "{} decoded PCM length differs from original: got {} scalars, expected {}", spec.resource, samples.len(), expected);
            PcmBuf::I16(samples)
        };
        #[cfg(not(target_os = "horizon"))]
        let samples = {
            let mut samples = Vec::with_capacity(expected);
            loop {
                ensure!(!cancelled(), "配乐已切换");
                let before = samples.len();
                samples.extend(decoder.by_ref().take(BLOCK));
                if samples.len() - before < BLOCK { break; }
            }
            ensure!(samples.len() == expected, "{} decoded PCM length differs from original: got {} scalars, expected {}", spec.resource, samples.len(), expected);
            PcmBuf::F32(samples)
        };
        Self::from_buf(
            samples,
            spec.channels,
            spec.sample_rate,
            spec.start_frame,
            spec.end_frame,
            spec.loop_frame,
        )
    }

    /// Build from PCM the original NWA decoder produced directly, with no
    /// WAV materialisation or rodio pass in between. The catalogued frame
    /// count must match exactly, as on the codec path.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub(super) fn from_pcm_i16(
        samples: Vec<i16>,
        channels: u16,
        rate: u32,
        spec: &MusicSpec,
    ) -> Result<Self> {
        ensure!(
            channels == spec.channels,
            "{} channel count changed",
            spec.resource
        );
        ensure!(
            rate == spec.sample_rate,
            "{} sample rate changed",
            spec.resource
        );
        let expected = spec
            .frame_count
            .checked_mul(usize::from(spec.channels))
            .ok_or_else(|| anyhow::anyhow!("{} PCM length overflow", spec.resource))?;
        ensure!(
            samples.len() == expected,
            "{} decoded PCM length differs from original: got {} scalars, expected {}",
            spec.resource,
            samples.len(),
            expected
        );
        Self::from_buf(
            PcmBuf::I16(samples),
            spec.channels,
            spec.sample_rate,
            spec.start_frame,
            spec.end_frame,
            spec.loop_frame,
        )
    }

    /// A silent mono source of `scalars` samples, for cache-size tests.
    #[cfg(test)]
    pub(super) fn test_source(scalars: usize) -> Self {
        Self::from_buf(PcmBuf::I16(vec![0; scalars]), 1, 1000, 0, scalars, 0).unwrap()
    }

    #[cfg(test)]
    fn new(
        samples: Vec<f32>,
        channels: u16,
        rate: u32,
        start: usize,
        end: usize,
        loop_start: usize,
    ) -> Result<Self> {
        Self::from_buf(PcmBuf::F32(samples), channels, rate, start, end, loop_start)
    }

    fn from_buf(
        samples: PcmBuf,
        channels: u16,
        rate: u32,
        start: usize,
        end: usize,
        loop_start: usize,
    ) -> Result<Self> {
        let channels =
            ChannelCount::new(channels).ok_or_else(|| anyhow::anyhow!("No PCM channels"))?;
        let sample_rate =
            SampleRate::new(rate).ok_or_else(|| anyhow::anyhow!("No PCM sample rate"))?;
        let n = usize::from(channels.get());
        ensure!(
            samples.len().is_multiple_of(n),
            "Incomplete PCM channel frame"
        );
        ensure!(
            start <= end && loop_start < end && end <= samples.len() / n,
            "Invalid original BGM range"
        );
        Ok(Self {
            pcm: Arc::new(MusicPcm {
                samples,
                channels,
                sample_rate,
                start,
                end,
                loop_start,
            }),
            cursor: start * n,
            looping: true,
        })
    }

    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub(super) fn pcm_bytes(&self) -> u64 {
        self.pcm.samples.bytes()
    }

    /// Whether another clone (a Player, a crossfade) still holds this PCM, so dropping this
    /// handle would free nothing.
    pub(super) fn shared(&self) -> bool {
        Arc::strong_count(&self.pcm) > 1
    }

    /// Logical elapsed time includes every loop; source position does not.
    fn frame_at(&self, elapsed: Duration) -> usize {
        let frames = elapsed.as_nanos() * u128::from(self.pcm.sample_rate.get()) / 1_000_000_000;
        let first = (self.pcm.end - self.pcm.start) as u128;
        if frames < first {
            self.pcm.start + frames as usize
        } else if !self.looping {
            self.pcm.end
        } else {
            self.pcm.loop_start
                + ((frames - first) % (self.pcm.end - self.pcm.loop_start) as u128) as usize
        }
    }
}

/// Exact PCM16 WAV matching the catalogue, taken as PCM directly.
/// `None` for anything else (Ogg, float WAV, a different length), so the
/// caller falls through to rodio and its existing validation errors.
fn wav_pcm16(
    data: &[u8],
    spec: &MusicSpec,
    expected: usize,
    cancelled: &dyn Fn() -> bool,
) -> Option<Result<MusicSource>> {
    if data.len() < 44 || &data[..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |at: usize| -> Option<u16> {
        Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
    };
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
    };
    let mut format = None;
    let mut pcm = None;
    let mut at = 12;
    while at + 8 <= data.len() {
        let size = u32_at(at + 4)? as usize;
        let body = data.get(at + 8..at + 8 + size)?;
        match &data[at..at + 4] {
            b"fmt " if size >= 16 => {
                format = Some((
                    u16_at(at + 8)?,
                    u16_at(at + 10)?,
                    u32_at(at + 12)?,
                    u16_at(at + 22)?,
                ));
            }
            b"data" => pcm = Some(body),
            _ => {}
        }
        at += 8 + size + (size % 2);
    }
    let (audio_format, channels, rate, bits) = format?;
    let pcm = pcm?;
    if audio_format != 1
        || bits != 16
        || channels != spec.channels
        || rate != spec.sample_rate
        || pcm.len() != expected.checked_mul(2)?
    {
        return None;
    }
    const BLOCK: usize = 32 * 1024;
    #[cfg(target_os = "horizon")]
    let samples = {
        let mut samples = Vec::with_capacity(expected);
        for chunk in pcm.chunks(BLOCK * 2) {
            if cancelled() {
                return Some(Err(anyhow::anyhow!("配乐已切换")));
            }
            samples.extend(
                chunk
                    .chunks_exact(2)
                    .map(|bytes| i16::from_le_bytes(bytes.try_into().unwrap())),
            );
        }
        PcmBuf::I16(samples)
    };
    #[cfg(not(target_os = "horizon"))]
    let samples = {
        let mut samples = Vec::with_capacity(expected);
        for chunk in pcm.chunks(BLOCK * 2) {
            if cancelled() {
                return Some(Err(anyhow::anyhow!("配乐已切换")));
            }
            // 32768, matching rodio's i16 conversion, so desktop samples
            // are unchanged from the codec path.
            samples.extend(
                chunk
                    .chunks_exact(2)
                    .map(|bytes| f32::from(i16::from_le_bytes(bytes.try_into().unwrap())) / 32768.),
            );
        }
        PcmBuf::F32(samples)
    };
    Some(MusicSource::from_buf(
        samples,
        spec.channels,
        spec.sample_rate,
        spec.start_frame,
        spec.end_frame,
        spec.loop_frame,
    ))
}

impl Iterator for MusicSource {
    type Item = f32;
    #[inline]
    fn next(&mut self) -> Option<f32> {
        let channels = usize::from(self.pcm.channels.get());
        if self.cursor >= self.pcm.end * channels {
            if !self.looping {
                return None;
            }
            self.cursor = self.pcm.loop_start * channels;
        }
        let sample = self.pcm.samples.get(self.cursor);
        self.cursor += 1;
        Some(sample)
    }
}

impl MusicSource {
    pub(super) fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }
}

impl Source for MusicSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        self.pcm.channels
    }
    fn sample_rate(&self) -> SampleRate {
        self.pcm.sample_rate
    }
    fn total_duration(&self) -> Option<Duration> {
        (!self.looping).then(|| {
            Duration::from_secs_f64(
                (self.pcm.end - self.pcm.start) as f64 / f64::from(self.pcm.sample_rate.get()),
            )
        })
    }

    fn try_seek(&mut self, elapsed: Duration) -> Result<(), SeekError> {
        // Rodio can call seek between channel samples. Keep the next channel
        // unchanged, so a seek can never swap the left and right channels.
        let channels = usize::from(self.pcm.channels.get());
        let channel = self.cursor % channels;
        let frame = self.frame_at(elapsed);
        self.cursor = frame * channels + if frame == self.pcm.end { 0 } else { channel };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn april29_ending_song_stops_and_restores_beyond_the_end() {
        let mut source = stereo(0, 5, 2);
        source.set_looping(false);
        assert_eq!(source.clone().count(), 10);
        assert_eq!(source.total_duration(), Some(Duration::from_millis(5)));
        source.next(); // Seek between stereo channels after reaching the end.
        source.try_seek(Duration::from_secs(100)).unwrap();
        assert_eq!(source.next(), None);
        source.try_seek(Duration::ZERO).unwrap();
        assert!(source.next().is_some());
    }

    fn stereo(start: usize, end: usize, loop_start: usize) -> MusicSource {
        let samples = (0..10)
            .flat_map(|frame| [frame as f32, 100. + frame as f32])
            .collect();
        MusicSource::new(samples, 2, 1000, start, end, loop_start).unwrap()
    }

    #[test]
    fn first_pass_and_subsequent_loops_use_separate_frame_ranges() {
        let source = stereo(1, 5, 3);
        let expected = [1, 2, 3, 4, 3, 4, 3, 4]
            .into_iter()
            .flat_map(|f| [f as f32, 100. + f as f32])
            .collect::<Vec<_>>();
        assert_eq!(source.take(expected.len()).collect::<Vec<_>>(), expected);
        // Native allows the loop to begin before the first pass start.
        let source = stereo(3, 5, 1);
        assert_eq!(
            source.step_by(2).take(8).collect::<Vec<_>>(),
            vec![3., 4., 1., 2., 3., 4., 1., 2.]
        );
    }

    #[test]
    fn restore_elapsed_matches_uninterrupted_playback_across_many_loops() {
        for frames in [0, 1, 3, 4, 5, 6, 7, 8, 99, 1000] {
            let expected = stereo(1, 5, 3)
                .skip(frames * 2)
                .take(16)
                .collect::<Vec<_>>();
            let mut restored = stereo(1, 5, 3);
            restored
                .try_seek(Duration::from_millis(frames as u64))
                .unwrap();
            assert_eq!(
                restored.take(16).collect::<Vec<_>>(),
                expected,
                "elapsed={frames}"
            );
        }
    }

    #[test]
    fn seek_between_stereo_channels_preserves_channel_and_full_future_loops() {
        let mut source = stereo(1, 5, 3);
        assert_eq!(source.next(), Some(1.)); // Next sample is right channel.
        source.try_seek(Duration::from_millis(5)).unwrap();
        assert_eq!(
            source.take(9).collect::<Vec<_>>(),
            vec![104., 3., 103., 4., 104., 3., 103., 4., 104.]
        );
        let mut source = stereo(1, 5, 3);
        source.try_seek(Duration::from_nanos(3_999_999)).unwrap();
        assert_eq!(source.next(), Some(4.)); // Integer truncation, no float rounding.
        source.try_seek(Duration::ZERO).unwrap();
        assert_eq!(source.next(), Some(101.)); // Preserve the pending right channel.
    }

    #[test]
    fn empty_or_incomplete_loop_ranges_are_rejected() {
        assert!(MusicSource::new(vec![0.; 20], 2, 1000, 0, 5, 5).is_err());
        assert!(MusicSource::new(vec![0.; 19], 2, 1000, 0, 5, 3).is_err());
        assert!(MusicSource::new(vec![0.; 20], 2, 1000, 0, 11, 3).is_err());
        assert!(MusicSource::new(vec![0.; 20], 0, 1000, 0, 5, 3).is_err());
    }
    #[test]
    fn i16_storage_loops_on_the_same_frames_as_f32() {
        // The Switch keeps this representation. Frame indexes must not move when the
        // samples are packed down. Values stay inside -1..1 so quantize does not clamp
        // distinct frames onto one code.
        let sample = |frame: i32, channel: i32| {
            quantize((frame as f32 * 0.1) * if channel == 0 { 1. } else { -1. })
        };
        let samples: Vec<i16> = (0..10)
            .flat_map(|frame| [sample(frame, 0), sample(frame, 1)])
            .collect();
        let source = MusicSource::from_buf(PcmBuf::I16(samples), 2, 1000, 1, 5, 3).unwrap();
        let frames: Vec<f32> = source.take(14).collect();
        let expect: Vec<f32> = [1, 2, 3, 4, 3, 4, 3]
            .into_iter()
            .flat_map(|frame| [sample(frame, 0), sample(frame, 1)])
            .map(|code| f32::from(code) * (1.0 / 32767.0))
            .collect();
        assert_eq!(frames, expect);
        assert!(MusicSource::from_buf(PcmBuf::I16(vec![0; 4]), 2, 1000, 0, 5, 3).is_err());
    }

    fn mono_spec(frames: usize) -> MusicSpec {
        MusicSpec {
            theme: "test".into(),
            resource: "BGMTEST".into(),
            asset: "assets/audio/test.ogg".into(),
            sample_rate: 1000,
            channels: 1,
            frame_count: frames,
            start_frame: 0,
            end_frame: frames,
            loop_frame: 0,
        }
    }

    #[test]
    fn direct_pcm_and_wav_pcm16_skip_the_codec_without_moving_samples() {
        let codes = [0i16, 16384, -16384, i16::MAX, i16::MIN];
        let spec = mono_spec(codes.len());
        let mut direct = MusicSource::from_pcm_i16(codes.to_vec(), 1, 1000, &spec).unwrap();
        direct.set_looping(false);
        let direct: Vec<f32> = direct.collect();
        // i16 storage reads back over 32767 on every target.
        let expect: Vec<f32> = codes.iter().map(|c| f32::from(*c) / 32767.).collect();
        assert_eq!(direct, expect);
        assert!(MusicSource::from_pcm_i16(codes.to_vec(), 2, 1000, &spec).is_err());
        assert!(MusicSource::from_pcm_i16(codes.to_vec(), 1, 2000, &spec).is_err());
        assert!(MusicSource::from_pcm_i16(vec![0; 4], 1, 1000, &spec).is_err());

        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + codes.len() as u32 * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend_from_slice(&1000u32.to_le_bytes());
        wav.extend_from_slice(&2000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(codes.len() as u32 * 2).to_le_bytes());
        for code in codes {
            wav.extend_from_slice(&code.to_le_bytes());
        }
        let mut source = MusicSource::decode(wav.clone(), &spec).unwrap();
        source.set_looping(false);
        let heard: Vec<f32> = source.collect();
        // Desktop keeps rodio's /32768 f32 samples; the Switch stores i16.
        #[cfg(not(target_os = "horizon"))]
        let expect: Vec<f32> = codes.iter().map(|c| f32::from(*c) / 32768.).collect();
        assert_eq!(heard, expect);
        // A length that disagrees with the catalogue still errors via rodio.
        assert!(MusicSource::decode(wav, &mono_spec(4)).is_err());
    }

}

#[cfg(test)]
mod may_tests {
    use super::*;
    #[test]
    #[ignore = "requires local original-audio fixtures"]
    fn may01_02_new_bgm_and_op_decode_to_the_recorded_pcm_lengths() {
        for id in ["BGM25B", "OP00"] {
            let spec = specification(id);
            let raw = crate::audio::music_bytes(id);
            let mut source = MusicSource::decode(raw, spec).unwrap();
            source.set_looping(id != "OP00");
            source.try_seek(Duration::from_secs(20)).unwrap();
            assert!(source.next().is_some());
            if id == "OP00" {
                source.try_seek(Duration::from_secs(160)).unwrap();
                assert!(source.next().is_none());
            }
        }
    }
}
