//! Timing and virtual texture slots. Desktop frames come from the player's original
//! game directory at playback; on the Switch (horizon) they come from the data
//! package banks, and the TV ending film streams from the SD card (below).
pub const OPENING_COUNT: usize = 4566;
pub const MEMORY_COUNT: usize = 7200;
pub const SLOTS: usize = OPENING_COUNT + MEMORY_COUNT;
pub fn start() -> usize {
    17 + crate::assets::CHAPTER_ART.len()
}

pub fn duration_ms(resource: &str) -> Option<u64> {
    match resource {
        "OP00" => Some(152818),
        "SZZC" => Some(240000),
        _ => None,
    }
}
pub fn frame_index(resource: &str, elapsed_ms: u64) -> usize {
    match resource {
        "OP00" => {
            (elapsed_ms.saturating_mul(30000) / 1001000).min(OPENING_COUNT as u64 - 1) as usize
        }
        "SZZC" => (elapsed_ms.saturating_mul(30) / 1000).min(MEMORY_COUNT as u64 - 1) as usize,
        _ => 0,
    }
}
pub fn texture(resource: &str, index: usize) -> Option<usize> {
    match resource {
        "OP00" if index < OPENING_COUNT => Some(start() + index),
        "SZZC" if index < MEMORY_COUNT => Some(start() + OPENING_COUNT + index),
        _ => None,
    }
}
pub fn frame(texture: usize) -> Option<(&'static str, usize)> {
    let i = texture.checked_sub(start())?;
    if i < OPENING_COUNT {
        Some(("OP00", i))
    } else if i < SLOTS {
        Some(("SZZC", i - OPENING_COUNT))
    } else {
        None
    }
}
pub fn frame_file(resource: &str, _: usize) -> &'static str {
    match resource {
        "OP00" => "mov/OP00_HIGH.wmv",
        "SZZC" => "mov/SZZC.omv",
        _ => "",
    }
}

/// Bank-backed OP00/SZZC frames in the Switch data package. Desktop has no
/// embedded frames: `movie_stream` decodes the player's original films into
/// the virtual slots above instead.
#[cfg(target_os = "horizon")]
pub fn frames(resource: &str) -> &'static [(usize, crate::asset_data::AssetData)] {
    match resource {
        "OP00" => crate::assets::OP00_FRAMES,
        "SZZC" => crate::assets::SZZC_FRAMES,
        _ => &[],
    }
}

/// Theme/resource id of the TV ending film: data-package banks with SD-card
/// streaming on the Switch, embedded frame banks on desktop (upstream).
pub const TV_ENDING: &str = "TV_ENDING";

/// How many distinct pictures the ending film has, from its size table alone.
pub fn tv_picture_count() -> usize {
    crate::asset_data::resolve(crate::assets::TV_ENDING_SIZES)
        .chunks_exact(4)
        .filter(|size| size.iter().any(|&b| b != 0))
        .count()
}

/// Whether the ending film is bound, without decoding (on the Switch: reading) its banks.
pub fn has_tv_film() -> bool {
    !crate::assets::TV_ENDING_BANKS.is_empty()
}

/// The original frame cadence is 24000/1001 Hz. Held frames share a texture.
/// Each little-endian size consumes one JPEG from the banks, or repeats the previous frame.
/// On the Switch a picture is only where it sits in its bank (slot, offset, length); the
/// banks stay on the SD card and `tv_stream` reads and decodes a few pictures ahead.
#[cfg(target_os = "horizon")]
pub struct TvEnding {
    pub pictures: Vec<(crate::asset_data::AssetData, u32, u32)>,
    timeline: Vec<usize>,
}

/// Desktop (upstream): the pictures are slices of the embedded banks.
#[cfg(not(target_os = "horizon"))]
pub struct TvEnding {
    pub pictures: Vec<&'static [u8]>,
    timeline: Vec<usize>,
}

impl TvEnding {
    pub fn picture_at(&self, elapsed_ms: u64) -> usize {
        let frame = elapsed_ms.saturating_mul(24) / 1001;
        self.timeline
            .get(frame as usize)
            .or_else(|| self.timeline.last())
            .copied()
            .unwrap_or(0)
    }

    #[cfg(not(target_os = "horizon"))]
    fn parse(sizes: &[u8], mut banks: impl Iterator<Item = &'static [u8]>) -> Option<Self> {
        // A damaged index must never poison the process-wide LazyLock.
        if sizes.is_empty() || sizes.len() % 4 != 0 {
            return None;
        }
        let mut pictures = Vec::new();
        let mut timeline = Vec::with_capacity(sizes.len() / 4);
        let mut bytes: &[u8] = &[];
        for size in sizes.chunks_exact(4) {
            let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
            if size > 0 {
                if bytes.is_empty() {
                    bytes = banks.next()?;
                }
                let (picture, remaining) = bytes.split_at_checked(size)?;
                pictures.push(picture);
                bytes = remaining;
            }
            // A zero is a hold, valid only after a real frame.
            timeline.push(pictures.len().checked_sub(1)?);
        }
        (bytes.is_empty() && banks.next().is_none()).then_some(Self { pictures, timeline })
    }
}

#[cfg(target_os = "horizon")]
pub static TV_FILM: std::sync::LazyLock<TvEnding> = std::sync::LazyLock::new(|| {
    let mut pictures = Vec::new();
    let mut timeline = Vec::new();
    let mut banks = crate::assets::TV_ENDING_BANKS.iter().copied();
    let mut bank = None;
    let mut offset = 0u32;
    let mut left = 0usize;
    for size in crate::asset_data::resolve(crate::assets::TV_ENDING_SIZES).chunks_exact(4) {
        let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
        if size > 0 {
            if left == 0 {
                let next = banks.next().expect("missing TV ending bank");
                left = crate::asset_data::slot_len(next);
                bank = Some(next);
                offset = 0;
            }
            pictures.push((bank.expect("TV ending bank"), offset, size as u32));
            offset += size as u32;
            left = left.saturating_sub(size);
        }
        timeline.push(pictures.len().saturating_sub(1));
    }
    TvEnding { pictures, timeline }
});

#[cfg(target_os = "horizon")]
pub use tv_stream::{forget as tv_forget, shown as tv_shown, take as tv_take};

/// The Switch's ending film: one thread reads and decodes the next pictures from the SD card
/// while the current one shows; the renderer takes each decoded picture once and uploads it.
#[cfg(target_os = "horizon")]
mod tv_stream {
    use std::{
        collections::BTreeMap,
        sync::{Condvar, Mutex, OnceLock},
    };

    const AHEAD: usize = 8;

    struct State {
        want: usize,
        shown: Option<usize>,
        uploaded: Option<usize>,
        ready: BTreeMap<usize, image::RgbaImage>,
    }

    struct Stream {
        state: Mutex<State>,
        wake: Condvar,
    }

    static STREAM: OnceLock<&'static Stream> = OnceLock::new();

    fn stream() -> &'static Stream {
        STREAM.get_or_init(|| {
            let stream: &'static Stream = Box::leak(Box::new(Stream {
                state: Mutex::new(State { want: 0, shown: None, uploaded: None, ready: BTreeMap::new() }),
                wake: Condvar::new(),
            }));
            std::thread::Builder::new()
                .name("tv-ending".into())
                .spawn(move || worker(stream))
                .expect("start the ending film decoder");
            stream
        })
    }

    fn worker(stream: &'static Stream) {
        let count = super::TV_FILM.pictures.len();
        loop {
            let next = {
                let mut state = stream.state.lock().unwrap();
                loop {
                    let want = state.want;
                    let floor = state.shown.unwrap_or(want).min(want);
                    state.ready.retain(|&k, _| k >= floor && k <= want + AHEAD * 2);
                    let uploaded = state.uploaded;
                    if let Some(p) = (want..(want + AHEAD).min(count))
                        .find(|p| !state.ready.contains_key(p) && uploaded != Some(*p))
                    {
                        break p;
                    }
                    state = stream.wake.wait(state).unwrap();
                }
            };
            let (bank, offset, len) = super::TV_FILM.pictures[next];
            let bytes = crate::asset_data::read_range(bank, offset as usize, len as usize);
            let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
                .map(|image| image.to_rgba8())
                .unwrap_or_else(|_| image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255])));
            stream.state.lock().unwrap().ready.insert(next, image);
        }
    }

    /// The picture to draw for `picture`: the newest one at or before it that is decoded or
    /// already on the GPU, or `None` while the first one is still decoding.
    pub fn shown(picture: usize) -> Option<usize> {
        let stream = stream();
        let mut state = stream.state.lock().unwrap();
        if state.want != picture {
            state.want = picture;
            stream.wake.notify_one();
        }
        let ready = state.ready.range(..=picture).next_back().map(|(&k, _)| k);
        let uploaded = state.uploaded.filter(|&u| u <= picture);
        let pick = ready.max(uploaded);
        if pick.is_some() {
            state.shown = pick;
        }
        pick
    }

    /// The decoded picture, handed to the renderer once.
    pub fn take(picture: usize) -> Option<image::RgbaImage> {
        let stream = stream();
        let mut state = stream.state.lock().unwrap();
        let image = state.ready.remove(&picture)?;
        state.uploaded = Some(picture);
        stream.wake.notify_one();
        Some(image)
    }

    /// The renderer dropped this picture's texture.
    pub fn forget(picture: usize) {
        if let Some(stream) = STREAM.get() {
            let mut state = stream.state.lock().unwrap();
            if state.uploaded == Some(picture) {
                state.uploaded = None;
            }
        }
    }
}

/// Validate dimensions before allocating a full pixel buffer or GPU texture.
pub fn decode_tv_frame(bytes: &[u8]) -> anyhow::Result<image::RgbaImage> {
    use image::ImageDecoder;
    let decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes))?;
    anyhow::ensure!(decoder.dimensions() == (1280, 720), "TV 动画画面尺寸不匹配");
    Ok(image::DynamicImage::from_decoder(decoder)?.into_rgba8())
}

#[cfg(not(target_os = "horizon"))]
pub static TV_FILM: std::sync::LazyLock<TvEnding> = std::sync::LazyLock::new(|| {
    let sizes = crate::assets::TV_ENDING_SIZES;
    let banks = crate::assets::TV_ENDING_BANKS.iter().copied();
    TvEnding::parse(sizes, banks).unwrap_or_else(|| {
        eprintln!("TV ending frame index is invalid; preserving soundtrack and captions");
        TvEnding {
            pictures: Vec::new(),
            timeline: Vec::new(),
        }
    })
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tv_bank_boundary_and_hold_keep_the_script_clock() {
        let film = TvEnding::parse(
            &[2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
            [b"ab".as_slice(), b"c"].into_iter(),
        )
        .unwrap();
        assert_eq!(film.picture_at(42), 0);
        assert_eq!(film.picture_at(84), 1);
        assert_eq!(film.picture_at(u64::MAX), 1);
        assert_eq!(film.pictures[1], b"c");
    }

    #[test]
    fn invalid_or_mis_sized_tv_frames_are_rejected() {
        assert!(decode_tv_frame(b"broken").is_err());
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[0, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert!(decode_tv_frame(&jpeg).is_err());
    }

    #[test]
    fn damaged_tv_index_is_recoverable() {
        for sizes in [
            &[][..],
            &[1, 0, 0],
            &[0; 4],
            &[3, 0, 0, 0],
            &[1, 0, 0, 0],
            &[2, 0, 0, 0, 1, 0, 0, 0],
        ] {
            assert!(TvEnding::parse(sizes, std::iter::once(b"ab".as_slice())).is_none());
        }
        assert!(TvEnding::parse(&[1, 0, 0, 0], [b"a".as_slice(), b"b"].into_iter()).is_none());
        assert_eq!(
            TvEnding {
                pictures: vec![],
                timeline: vec![]
            }
            .picture_at(0),
            0
        );
    }
}
