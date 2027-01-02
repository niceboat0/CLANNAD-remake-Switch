//! Timing and virtual texture slots only. Frames come from local media at playback.
pub const OPENING_COUNT: usize = 4566;
pub const MEMORY_COUNT: usize = 7200;
pub const SLOTS: usize = OPENING_COUNT + MEMORY_COUNT;
pub fn start() -> usize {
    17 + crate::assets::CHAPTER_ART.len()
}

pub fn duration_ms(resource: &str) -> Option<u64> {
    if resource == "OP00" && let Some(content) = crate::content::active() {
        return (!content.opening.is_empty()).then(|| (content.opening.len() as u64 * 1000 + 15) / 30);
    }
    match resource {
        "OP00" => Some(152818),
        "SZZC" => Some(240000),
        _ => None,
    }
}
pub fn frame_index(resource: &str, elapsed_ms: u64) -> usize {
    if let Some(book) = crate::content::active() {
        return ((elapsed_ms.saturating_mul(30)/1000) as usize).min(book.opening.len().saturating_sub(1));
    }
    match resource {
        "OP00" => {
            (elapsed_ms.saturating_mul(30000) / 1001000).min(OPENING_COUNT as u64 - 1) as usize
        }
        "SZZC" => (elapsed_ms.saturating_mul(30) / 1000).min(MEMORY_COUNT as u64 - 1) as usize,
        _ => 0,
    }
}
pub fn texture(resource: &str, index: usize) -> Option<usize> {
    if let Some(book) = crate::content::active() {
        return book.opening.get(index).filter(|_| resource=="OP00").map(|(i,_)| *i);
    }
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
    #[cfg(target_os = "horizon")]
    {
        !crate::assets::TV_ENDING_BANKS.is_empty()
    }
    #[cfg(not(target_os = "horizon"))]
    {
        !TV_FILM.pictures.is_empty()
    }
}

/// The original frame cadence is 24000/1001 Hz. Held frames share a texture.
/// Each little-endian size consumes one JPEG from the banks, or repeats the previous frame.
#[cfg(not(target_os = "horizon"))]
pub struct TvEnding {
    pub pictures: Vec<&'static [u8]>,
    timeline: Vec<usize>,
}

/// On the Switch a picture is only where it sits in its bank (slot, offset, length); the
/// banks stay on the SD card and `tv_stream` reads and decodes a few pictures ahead.
#[cfg(target_os = "horizon")]
pub struct TvEnding {
    pub pictures: Vec<(crate::asset_data::AssetData, u32, u32)>,
    timeline: Vec<usize>,
}

impl TvEnding {
    pub fn picture_at(&self, elapsed_ms: u64) -> usize {
        let frame = elapsed_ms.saturating_mul(24) / 1001;
        self.timeline.get(frame as usize).or_else(|| self.timeline.last()).copied().unwrap_or(0)
    }
}

/// Validate dimensions before allocating a full pixel buffer or GPU texture.
pub fn decode_tv_frame(bytes: &[u8]) -> anyhow::Result<image::RgbaImage> {
    use image::ImageDecoder;
    let decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes))?;
    anyhow::ensure!(decoder.dimensions() == (1280, 720), "TV 动画画面尺寸不匹配");
    decode_jpeg_rgba(decoder)
}

/// Decodes a film frame straight into its RGBA buffer: the RGB pixels land in the front of the
/// one buffer and are spread out in place, instead of a second full-size RGBA copy (into_rgba8)
/// per frame. Non-RGB JPEGs (grey) take the converting path.
pub fn decode_jpeg_rgba<R: std::io::BufRead + std::io::Seek>(
    decoder: image::codecs::jpeg::JpegDecoder<R>,
) -> anyhow::Result<image::RgbaImage> {
    use image::ImageDecoder;
    let (width, height) = decoder.dimensions();
    if decoder.color_type() != image::ColorType::Rgb8 {
        return Ok(image::DynamicImage::from_decoder(decoder)?.into_rgba8());
    }
    let pixels = width as usize * height as usize;
    let mut buffer = vec![0u8; pixels * 4];
    decoder.read_image(&mut buffer[..pixels * 3])?;
    rgb_to_rgba_in_place(&mut buffer, pixels);
    image::RgbaImage::from_raw(width, height, buffer)
        .ok_or_else(|| anyhow::anyhow!("影片画面缓冲区大小不符"))
}

/// `buffer` holds `pixels` RGB pixels at its front and has room for as many RGBA pixels.
/// Walks back to front, so no pixel is overwritten before it is read.
fn rgb_to_rgba_in_place(buffer: &mut [u8], pixels: usize) {
    assert!(buffer.len() >= pixels * 4);
    for i in (0..pixels).rev() {
        let (r, g, b) = (buffer[i * 3], buffer[i * 3 + 1], buffer[i * 3 + 2]);
        buffer[i * 4..i * 4 + 4].copy_from_slice(&[r, g, b, 255]);
    }
}

#[cfg(test)]
mod rgba_tests {
    #[test]
    fn rgb_spreads_to_rgba_in_place() {
        let rgb = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
        let mut buffer = vec![0u8; 12];
        buffer[..9].copy_from_slice(&rgb);
        super::rgb_to_rgba_in_place(&mut buffer, 3);
        assert_eq!(buffer, [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255]);
    }

    #[test]
    fn jpeg_decodes_to_the_same_rgba_as_the_converting_path() {
        let mut source = image::RgbImage::new(16, 8);
        for (x, y, p) in source.enumerate_pixels_mut() {
            *p = image::Rgb([(x * 16) as u8, (y * 32) as u8, 128]);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&source)
            .unwrap();
        let expected = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
            .unwrap()
            .into_rgba8();
        let decoder =
            image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&jpeg[..])).unwrap();
        assert_eq!(super::decode_jpeg_rgba(decoder).unwrap(), expected);
    }
}

pub static TV_FILM: std::sync::LazyLock<TvEnding> = std::sync::LazyLock::new(|| {
    load_tv_film().unwrap_or_else(|| {
        eprintln!("TV ending frame index is invalid; preserving soundtrack and captions");
        TvEnding {
            pictures: Vec::new(),
            timeline: Vec::new(),
        }
    })
});

fn load_tv_film() -> Option<TvEnding> {
    let sizes = crate::asset_data::resolve(crate::assets::TV_ENDING_SIZES);
    if sizes.is_empty() || sizes.len() % 4 != 0 { return None; }
    let mut pictures = Vec::new();
    let mut timeline = Vec::with_capacity(sizes.len()/4);
    let mut banks = crate::assets::TV_ENDING_BANKS.iter().copied();
    let mut bank = None;
    let mut offset = 0usize;
    let mut left = 0usize;
    for size in sizes.chunks_exact(4) {
        let size = u32::from_le_bytes(size.try_into().ok()?) as usize;
        if size > 0 {
            if left == 0 {
                let next = banks.next()?;
                #[cfg(target_os = "horizon")]
                { left = crate::asset_data::slot_len(next); }
                #[cfg(not(target_os = "horizon"))]
                { left = next.len(); }
                bank = Some(next);
                offset = 0;
            }
            left = left.checked_sub(size)?;
            let end = offset.checked_add(size)?;
            #[cfg(target_os = "horizon")]
            pictures.push((bank?, u32::try_from(offset).ok()?, size as u32));
            #[cfg(not(target_os = "horizon"))]
            pictures.push(bank?.get(offset..end)?);
            offset = end;
        }
        timeline.push(pictures.len().checked_sub(1)?);
    }
    (left == 0 && banks.next().is_none()).then_some(TvEnding { pictures, timeline })
}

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
            crate::spawn_worker(std::thread::Builder::new().name("tv-ending".into()), 2, move || {
                worker(stream)
            })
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
            let image = super::decode_tv_frame(&bytes)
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
