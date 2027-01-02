//! Timeline and save previews have their own bounded, asynchronous image cache.
use super::{Quad, upload};
use anyhow::{Context, Result};
use image::RgbaImage;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, mpsc},
};

const EDGE: u32 = 384;
const CACHE_BYTES: u64 = 32 * 1024 * 1024;
const PENDING_LIMIT: usize = 6;
const WORKERS: usize = 3;

// Cropped layers can occupy fewer pixels on screen than the full image.
// Compare the uncropped size with the preview resolution in physical pixels.
pub(super) fn needs_detail(quad: &Quad, scale: f32) -> bool {
    (0..2).any(|axis| {
        let span = quad.uv[axis + 2].abs();
        span > 0. && quad.rect[axis + 2].abs() * scale > EDGE as f32 * span
    })
}

struct Request {
    index: usize,
    bytes: clannad_remake::asset_data::AssetData,
}

struct Texture {
    group: wgpu::BindGroup,
    bytes: u64,
    last_used: u64,
}

pub(super) struct Cache {
    requests: mpsc::SyncSender<Request>,
    results: mpsc::Receiver<(usize, Result<RgbaImage>)>,
    pending: HashSet<usize>,
    unavailable: HashSet<usize>,
    textures: HashMap<usize, Texture>,
    placeholder: Option<wgpu::BindGroup>,
}

fn decode(index: usize, bytes: &[u8]) -> Result<RgbaImage> {
    Ok(clannad_remake::content::decode_texture(index, bytes)?
        .thumbnail(EDGE, EDGE)
        .to_rgba8())
}

impl Cache {
    /// (resident bytes, entries) for the Switch perf log.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub(super) fn stats(&self) -> (u64, usize) {
        (self.textures.values().map(|t| t.bytes).sum(), self.textures.len())
    }

    pub fn new() -> Result<Self> {
        let (requests, work) = mpsc::sync_channel::<Request>(PENDING_LIMIT);
        let (completed, results) = mpsc::channel();
        let after = clannad_remake::content::active().is_some();
        // Save/CG/music pages show many cards at once; each thumbnail is a
        // full-size 2x decode before shrinking, so a single worker made
        // cards appear one by one. Three workers share the request queue
        // (the mutex is only held while receiving, not while decoding).
        let work = Arc::new(Mutex::new(work));
        // The .nro's applet heap cannot hold three full-size decodes at once.
        let workers = if clannad_remake::full_memory() { WORKERS } else { 1 };
        for worker in 0..workers {
            let work = work.clone();
            let completed = completed.clone();
            std::thread::Builder::new()
                .name(format!("timeline-thumbnails-{worker}"))
                .spawn(move || {
                    clannad_remake::tune_worker(1 + (worker as i32 & 1), 0b110, 0);
                    clannad_remake::content::select(after);
                    loop {
                        let request = {
                            let work = work.lock().unwrap_or_else(|e| e.into_inner());
                            work.recv()
                        };
                        let Ok(Request { index, bytes }) = request else { break };
                        let result = match super::hd_art::patch::image(index) {
                            Some(image) => Ok(image.thumbnail(EDGE, EDGE).into_rgba8()),
                            None => {
                                let data = clannad_remake::asset_data::load(bytes);
                                decode(index, data.as_ref())
                            }
                        };
                        if completed.send((index, result)).is_err() {
                            break;
                        }
                    }
                })
                .context("start timeline thumbnail decoder")?;
        }
        Ok(Self {
            requests,
            results,
            pending: HashSet::new(),
            unavailable: HashSet::new(),
            textures: HashMap::new(),
            placeholder: None,
        })
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        quads: &[Quad],
        precache: &[usize],
        bytes: &[Option<clannad_remake::asset_data::AssetData>],
        frame: u64,
    ) {
        let active: HashSet<_> = quads
            .iter()
            .filter(|q| q.thumbnail)
            .map(|q| q.texture)
            .collect();
        if !active.is_empty() && self.placeholder.is_none() {
            self.placeholder = Some(upload(
                device,
                queue,
                layout,
                sampler,
                &RgbaImage::new(1, 1),
            ));
        }
        while let Ok((index, result)) = self.results.try_recv() {
            self.pending.remove(&index);
            match result {
                Ok(image) => {
                    self.textures.insert(
                        index,
                        Texture {
                            bytes: u64::from(image.width()) * u64::from(image.height()) * 4,
                            group: upload(device, queue, layout, sampler, &image),
                            last_used: frame,
                        },
                    );
                }
                Err(error) => {
                    #[cfg(debug_assertions)]
                    eprintln!("Timeline thumbnail {index}: {error}");
                    let _ = error;
                    self.unavailable.insert(index);
                }
            }
        }
        self.unavailable
            .retain(|index| active.contains(index) || precache.contains(index));
        for index in &active {
            if let Some(texture) = self.textures.get_mut(index) {
                texture.last_used = frame;
            }
        }
        let mut resident: u64 = self.textures.values().map(|t| t.bytes).sum();
        if resident > CACHE_BYTES {
            let mut old: Vec<_> = self
                .textures
                .iter()
                .filter(|(i, _)| !active.contains(*i) && !precache.contains(*i))
                .map(|(&i, t)| (t.last_used, i))
                .collect();
            old.sort_unstable();
            for (_, index) in old {
                resident -= self.textures.remove(&index).unwrap().bytes;
                if resident <= CACHE_BYTES {
                    break;
                }
            }
        }
        // At most two decodes can be in flight, including completed results.
        // Every frame picks from what is visible now, without an offscreen backlog.
        let mut ordered: Vec<&Quad> = quads.iter().filter(|q| q.thumbnail).collect();
        ordered.sort_by(|a, b| {
            let area = |q: &Quad| q.rect[2].abs() * q.rect[3].abs();
            area(b).partial_cmp(&area(a)).unwrap_or(std::cmp::Ordering::Equal)
        });
        for quad in ordered {
            let index = quad.texture;
            if self.pending.len() >= PENDING_LIMIT {
                break;
            }
            if self.textures.contains_key(&index)
                || self.pending.contains(&index)
                || self.unavailable.contains(&index)
            {
                continue;
            }
            let Some(Some(bytes)) = bytes.get(index) else {
                continue;
            };
            match self.requests.try_send(Request { index, bytes: *bytes }) {
                Ok(()) => {
                    self.pending.insert(index);
                }
                Err(mpsc::TrySendError::Full(_)) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.unavailable.insert(index);
                }
            }
        }
        // Idle precache (save cards warmed from the title): only
        // when every visible thumbnail is resident or in flight, so
        // it never delays the page the user is looking at.
        let visible_missing = active.iter().any(|index| {
            !self.textures.contains_key(index)
                && !self.pending.contains(index)
                && !self.unavailable.contains(index)
                && bytes.get(*index).is_some_and(Option::is_some)
        });
        if !visible_missing {
            for &index in precache {
                if self.pending.len() >= PENDING_LIMIT {
                    break;
                }
                if self.textures.contains_key(&index)
                    || self.pending.contains(&index)
                    || self.unavailable.contains(&index)
                {
                    continue;
                }
                let Some(Some(bytes)) = bytes.get(index) else {
                    continue;
                };
                match self.requests.try_send(Request { index, bytes: *bytes }) {
                    Ok(()) => {
                        self.pending.insert(index);
                    }
                    Err(mpsc::TrySendError::Full(_)) => break,
                    Err(mpsc::TrySendError::Disconnected(_)) => {
                        self.unavailable.insert(index);
                    }
                }
            }
        }
    }

    pub fn ready(&self, index: usize) -> bool {
        self.textures.contains_key(&index)
    }

    pub fn get(&self, index: usize) -> &wgpu::BindGroup {
        self.textures
            .get(&index)
            .map(|t| &t.group)
            .or(self.placeholder.as_ref())
            .expect("prepared timeline preview")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba};
    use std::{io::Cursor, time::Duration};

    fn png() -> Vec<u8> {
        let image = RgbaImage::from_pixel(900, 450, Rgba([40, 80, 120, 128]));
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn only_refine_when_the_cropped_preview_is_smaller_than_the_display() {
        let mut frame = crate::render::Frame::default();
        frame.image([0., 0., 192., 108.], 3, 1.);
        let mut quad = frame.quads.pop().unwrap();
        assert!(!needs_detail(&quad, 2.));
        assert!(needs_detail(&quad, 3.));
        quad.uv[2] = 0.25;
        assert!(needs_detail(&quad, 1.));
    }

    #[test]
    fn preview_preserves_aspect_ratio_and_transparency() {
        let image = decode(1, &png()).unwrap();
        assert_eq!(image.dimensions(), (384, 192));
        assert_eq!(image.get_pixel(100, 100), &Rgba([40, 80, 120, 128]));
    }

    #[test]
    fn worker_decodes_and_reports_failures_without_loading_the_render_thread() {
        let cache = Cache::new().unwrap();
        // Render-side requests borrow compressed bytes; the worker owns the pixel allocation.
        assert!(
            cache
                .requests
                .try_send(Request {
                    index: 7,
                    bytes: include_bytes!("../../../assets/art/opening-v3/sky.png")
                })
                .is_ok()
        );
        let (index, image) = cache.results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(index, 7);
        assert!(image.unwrap().width() <= EDGE);
        assert!(
            cache
                .requests
                .try_send(Request {
                    index: 9,
                    bytes: b"invalid image"
                })
                .is_ok()
        );
        let (index, image) = cache.results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(index, 9);
        assert!(image.is_err());
    }
}
