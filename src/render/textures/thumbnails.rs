//! Compact timeline previews have their own bounded, asynchronous image cache.
use super::{Quad, upload};
use anyhow::{Context, Result};
use image::RgbaImage;
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, mpsc},
};

/// Previews asked for before any frame draws them (the save page's next cards, prefetched
/// while the title is up). Decoded only when nothing visible is waiting.
static WARM: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Queue these previews for a background decode. Replaces the previous request.
pub fn request_thumbnails(indices: &[usize]) {
    let mut queue = WARM.lock().unwrap_or_else(|e| e.into_inner());
    queue.clear();
    for &index in indices {
        if !queue.contains(&index) {
            queue.push(index);
        }
    }
}

fn probe(stage: impl FnOnce() -> String) {
    if clannad_remake::archive_probe::active() {
        clannad_remake::archive_probe::mark(&stage());
    }
}

const EDGE: u32 = 384;
const CACHE_BYTES: u64 = 32 * 1024 * 1024;
const PENDING_LIMIT: usize = 2;

struct Request {
    index: usize,
    bytes: clannad_remake::asset_data::AssetData,
}

struct Decoded {
    index: usize,
    image: Result<RgbaImage>,
    read_ms: f64,
    decode_ms: f64,
}

struct Texture {
    group: wgpu::BindGroup,
    bytes: u64,
    last_used: u64,
}

pub(super) struct Cache {
    requests: mpsc::SyncSender<Request>,
    results: mpsc::Receiver<Decoded>,
    pending: HashSet<usize>,
    unavailable: HashSet<usize>,
    textures: HashMap<usize, Texture>,
    placeholder: Option<wgpu::BindGroup>,
}

fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    Ok(image::load_from_memory(bytes)?
        .thumbnail(EDGE, EDGE)
        .to_rgba8())
}

impl Cache {
    pub fn new() -> Result<Self> {
        let (requests, work) = mpsc::sync_channel::<Request>(PENDING_LIMIT);
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("timeline-thumbnails".into())
            .spawn(move || {
                while let Ok(Request { index, bytes }) = work.recv() {
                    let started = std::time::Instant::now();
                    let data = clannad_remake::asset_data::load(bytes);
                    let read_ms = started.elapsed().as_secs_f64() * 1000.;
                    let image = decode(&data);
                    drop(data);
                    let decode_ms = started.elapsed().as_secs_f64() * 1000. - read_ms;
                    let done = Decoded {
                        index,
                        image,
                        read_ms,
                        decode_ms,
                    };
                    if completed.send(done).is_err() {
                        break;
                    }
                }
            })
            .context("start timeline thumbnail decoder")?;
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
        while let Ok(Decoded {
            index,
            image: result,
            read_ms,
            decode_ms,
        }) = self.results.try_recv()
        {
            self.pending.remove(&index);
            match result {
                Ok(image) => {
                    let started = std::time::Instant::now();
                    self.textures.insert(
                        index,
                        Texture {
                            bytes: u64::from(image.width()) * u64::from(image.height()) * 4,
                            group: upload(device, queue, layout, sampler, &image),
                            last_used: frame,
                        },
                    );
                    probe(|| {
                        format!(
                            "缩略图 #{index} 读取{read_ms:.1}ms 解码{decode_ms:.1}ms 上传{:.1}ms",
                            started.elapsed().as_secs_f64() * 1000.
                        )
                    });
                }
                Err(error) => {
                    #[cfg(debug_assertions)]
                    eprintln!("Timeline thumbnail {index}: {error}");
                    probe(|| format!("缩略图 #{index} 解码失败: {error}"));
                    let _ = error;
                    self.unavailable.insert(index);
                }
            }
        }
        if clannad_remake::archive_probe::active() {
            let waiting = active
                .iter()
                .filter(|i| !self.textures.contains_key(*i) && !self.unavailable.contains(*i))
                .count();
            clannad_remake::archive_probe::thumbnails(waiting, active.len());
        }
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
                .filter(|(i, _)| !active.contains(*i))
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
        // Every frame picks from what is visible now first; requested previews (`WARM`)
        // only fill a free decoder.
        let warm: Vec<usize> = {
            let mut queue = WARM.lock().unwrap_or_else(|e| e.into_inner());
            queue.retain(|i| !self.textures.contains_key(i) && !self.unavailable.contains(i));
            queue.clone()
        };
        let visible = quads.iter().filter(|q| q.thumbnail).map(|q| q.texture);
        for index in visible.chain(warm) {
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
                    let shown = active.contains(&index);
                    probe(|| {
                        format!(
                            "缩略图请求 #{index}{}",
                            if shown { "" } else { "（预取）" }
                        )
                    });
                }
                Err(mpsc::TrySendError::Full(_)) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.unavailable.insert(index);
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
    fn preview_preserves_aspect_ratio_and_transparency() {
        let image = decode(&png()).unwrap();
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
        let done = cache.results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(done.index, 7);
        assert!(done.image.unwrap().width() <= EDGE);
        assert!(
            cache
                .requests
                .try_send(Request {
                    index: 9,
                    bytes: b"invalid image"
                })
                .is_ok()
        );
        let done = cache.results.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(done.index, 9);
        assert!(done.image.is_err());
    }
}
