//! Upload only artwork used by the current frame; keep a small GPU cache.
use super::{PresentedArtwork, Quad, hd_art};
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{Mutex, mpsc},
};
use wgpu::util::DeviceExt;
mod thumbnails;
pub use thumbnails::request_thumbnails;

/// Full-size artwork asked for ahead of the frame that draws it (the save page's load zoom),
/// decoded off the render thread one picture at a time.
static WARM_FULL: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// Texture indices whose full-size artwork is uploaded, for [`full_art_ready`].
static RESIDENT: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

/// Decode these textures at full size in the background, in order, so a later frame that
/// draws them does not decode them on the render thread. Replaces the previous request.
pub fn request_full_art(indices: &[usize]) {
    let mut queue = WARM_FULL.lock().unwrap_or_else(|e| e.into_inner());
    queue.clear();
    for &index in indices {
        if !queue.contains(&index) {
            queue.push(index);
        }
    }
}

/// True when every listed texture is resident at full size (or cannot be decoded ahead).
pub fn full_art_ready(indices: &[usize]) -> bool {
    let resident = RESIDENT.lock().unwrap_or_else(|e| e.into_inner());
    let queue = WARM_FULL.lock().unwrap_or_else(|e| e.into_inner());
    indices.iter().all(|index| {
        resident.as_ref().is_some_and(|set| set.contains(index)) || !queue.contains(index)
    })
}

fn set_resident(index: usize, resident: bool) {
    let mut set = RESIDENT.lock().unwrap_or_else(|e| e.into_inner());
    let set = set.get_or_insert_with(HashSet::new);
    if resident {
        set.insert(index);
    } else {
        set.remove(&index);
    }
}

fn probe(stage: impl FnOnce() -> String) {
    if clannad_remake::archive_probe::active() {
        clannad_remake::archive_probe::mark(&stage());
    }
}

struct WarmResult {
    index: usize,
    image: Result<RgbaImage>,
    decode_ms: f64,
}

/// The background full-size decoder. At most one picture is decoded or waiting for upload,
/// so it never holds more than one extra RGBA image (the Switch runs close to its memory limit).
struct Warm {
    requests: mpsc::SyncSender<(usize, clannad_remake::asset_data::AssetData)>,
    results: mpsc::Receiver<WarmResult>,
    pending: Option<usize>,
    failed: HashSet<usize>,
}

impl Warm {
    fn new() -> Option<Self> {
        let (requests, work) =
            mpsc::sync_channel::<(usize, clannad_remake::asset_data::AssetData)>(1);
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("full-artwork".into())
            .spawn(move || {
                while let Ok((index, bytes)) = work.recv() {
                    let started = std::time::Instant::now();
                    let image = image::load_from_memory(&clannad_remake::asset_data::load(bytes))
                        .map(|image| image.to_rgba8())
                        .map_err(anyhow::Error::from);
                    let decode_ms = started.elapsed().as_secs_f64() * 1000.;
                    if completed
                        .send(WarmResult {
                            index,
                            image,
                            decode_ms,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            requests,
            results,
            pending: None,
            failed: HashSet::new(),
        })
    }
}

const HD_CACHE_BYTES: u64 = 256 * 1024 * 1024;
const HD_PENDING_LIMIT: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct HdKey {
    entry: usize,
    edge: u32,
}

struct HdRequest {
    key: HdKey,
    standard: &'static [u8],
}

struct HdTexture {
    group: wgpu::BindGroup,
    scale: u32,
    bytes: u64,
    last_used: u64,
}

struct HdCache {
    pack: &'static hd_art::Pack,
    entries: Vec<Option<usize>>,
    requests: mpsc::Sender<HdRequest>,
    results: mpsc::Receiver<(HdKey, Result<RgbaImage>)>,
    pending: HashSet<HdKey>,
    unavailable: HashSet<usize>,
    textures: HashMap<HdKey, HdTexture>,
    edge: u32,
}

impl HdCache {
    fn new(pack: &'static hd_art::Pack, sources: &[Option<&str>]) -> Option<Self> {
        let (requests, work) = mpsc::channel::<HdRequest>();
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("hd-artwork".into())
            .spawn(move || {
                while let Ok(HdRequest { key, standard }) = work.recv() {
                    if completed
                        .send((key, pack.decode(key.entry, standard, key.edge)))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            pack,
            entries: sources
                .iter()
                .map(|source| source.and_then(|path| pack.entry(path)))
                .collect(),
            requests,
            results,
            pending: HashSet::new(),
            unavailable: HashSet::new(),
            textures: HashMap::new(),
            edge: 0,
        })
    }

    fn key(&self, quad: &Quad) -> Option<HdKey> {
        if self.edge == 0 || quad.standard_art || quad.thumbnail {
            return None;
        }
        Some(HdKey {
            entry: self.entries.get(quad.texture).copied().flatten()?,
            edge: self.edge,
        })
    }

    fn trim(&mut self, active: &HashSet<HdKey>) {
        let mut resident: u64 = self.textures.values().map(|texture| texture.bytes).sum();
        if resident <= HD_CACHE_BYTES {
            return;
        }
        let mut candidates = self
            .textures
            .iter()
            .map(|(&key, texture)| (active.contains(&key), texture.last_used, key))
            .collect::<Vec<_>>();
        candidates.sort_unstable_by_key(|&(active, last_used, _)| (active, last_used));
        for (_, _, key) in candidates {
            resident -= self.textures.remove(&key).unwrap().bytes;
            if resident <= HD_CACHE_BYTES {
                break;
            }
        }
    }
}

pub(super) struct TextureCache {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bytes: Vec<Option<clannad_remake::asset_data::AssetData>>,
    artwork_paths: Vec<Option<&'static str>>,
    groups: Vec<Option<wgpu::BindGroup>>,
    last_used: Vec<u64>,
    frame: u64,
    hd: Option<HdCache>,
    thumbnails: thumbnails::Cache,
    warm: Option<Warm>,
    /// The Switch: an ending-film texture uploaded black because its picture was not decoded
    /// yet; dropped next frame so the real picture replaces it.
    #[cfg(target_os = "horizon")]
    tv_placeholder: Option<usize>,
}

impl TextureCache {
    pub fn new(
        layout: wgpu::BindGroupLayout,
        sampler: wgpu::Sampler,
        bytes: Vec<Option<clannad_remake::asset_data::AssetData>>,
        sources: Vec<Option<&'static str>>,
    ) -> Result<Self> {
        let count = bytes.len();
        Ok(Self {
            layout,
            sampler,
            bytes,
            hd: hd_art::installed().and_then(|pack| HdCache::new(pack, &sources)),
            artwork_paths: sources,
            groups: (0..count).map(|_| None).collect(),
            last_used: vec![0; count],
            frame: 0,
            thumbnails: thumbnails::Cache::new()?,
            warm: Warm::new(),
            #[cfg(target_os = "horizon")]
            tv_placeholder: None,
        })
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        quads: &[Quad],
        hd_enabled: bool,
        scale: f32,
    ) -> Result<()> {
        self.frame += 1;
        #[cfg(target_os = "horizon")]
        if let Some(index) = self.tv_placeholder.take() {
            self.groups[index] = None;
            set_resident(index, false);
        }
        self.thumbnails.prepare(device, queue, &self.layout, &self.sampler, quads, &self.bytes, self.frame);
        if let Some(hd) = &mut self.hd {
            // Choose a sampling size for the current viewport. Decode one source
            // at a time off the render thread while the bundled art remains visible.
            let desired = super::W * scale * 1.25;
            hd.edge = if hd_enabled {
                // Pack sources can be up to 2048 px before upscaling.
                [2160, 2880, 4096]
                    .into_iter()
                    .find(|&edge| edge as f32 >= desired)
                    .unwrap_or(4096)
                    .min(device.limits().max_texture_dimension_2d)
            } else {
                0
            };
            hd.textures.retain(|key, _| key.edge == hd.edge);
            let active = quads
                .iter()
                .filter_map(|quad| hd.key(quad))
                .collect::<HashSet<_>>();
            while let Ok((key, result)) = hd.results.try_recv() {
                hd.pending.remove(&key);
                match result {
                    Ok(image) if active.contains(&key) => {
                        #[cfg(debug_assertions)]
                        eprintln!(
                            "HD artwork: {} ({}x{})",
                            hd.pack.path(key.entry).display(),
                            image.width(),
                            image.height()
                        );
                        hd.textures.insert(
                            key,
                            HdTexture {
                                bytes: u64::from(image.width()) * u64::from(image.height()) * 4,
                                group: upload(device, queue, &self.layout, &self.sampler, &image),
                                scale: hd.pack.scale(key.entry),
                                last_used: self.frame,
                            },
                        );
                    }
                    Ok(_) => {}
                    Err(error) => {
                        #[cfg(debug_assertions)]
                        eprintln!(
                            "HD fallback: {}: {error}",
                            hd.pack.path(key.entry).display()
                        );
                        let _ = error;
                        hd.unavailable.insert(key.entry);
                    }
                }
            }
            hd.trim(&active);
            for quad in quads {
                let Some(key) = hd.key(quad) else { continue };
                if let Some(texture) = hd.textures.get_mut(&key) {
                    texture.last_used = self.frame;
                } else if hd.pending.len() < HD_PENDING_LIMIT
                    && !hd.unavailable.contains(&key.entry)
                    && let Some(standard) = self.bytes[quad.texture]
                    && hd.pending.insert(key)
                {
                    if hd.requests.send(HdRequest { key, standard: clannad_remake::asset_data::resolve(standard) }).is_err() {
                        hd.pending.remove(&key);
                        hd.unavailable.insert(key.entry);
                    }
                }
            }
        }
        self.prepare_warm(device, queue);
        let used: HashSet<_> = quads
            .iter()
            .filter(|quad| !quad.thumbnail && self.hd_texture(quad).is_none())
            .map(|quad| quad.texture)
            .collect();
        for &index in &used {
            ensure!(
                index < self.bytes.len(),
                "Invalid artwork texture index {index}"
            );
            self.last_used[index] = self.frame;
            if self.groups[index].is_some() {
                continue;
            }
            #[cfg(target_os = "horizon")]
            if (super::TV_ENDING_TEXTURE
                ..super::TV_ENDING_TEXTURE + clannad_remake::movies::TV_FILM.pictures.len())
                .contains(&index)
            {
                let image = clannad_remake::movies::tv_take(index - super::TV_ENDING_TEXTURE)
                    .unwrap_or_else(|| {
                        self.tv_placeholder = Some(index);
                        RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
                    });
                self.groups[index] = Some(upload(device, queue, &self.layout, &self.sampler, &image));
                set_resident(index, true);
                continue;
            }
            let decode_started = std::time::Instant::now();
            let image = if index == super::TITLE_LETTERS_TEXTURE {
                Cow::Borrowed(&crate::title_lettering::ATLAS.image)
            } else if (super::TIMELINE_NAV_TEXTURE..super::TIMELINE_NAV_TEXTURE+3).contains(&index) {
                Cow::Owned(crate::ui::timeline_navigation_texture(index-super::TIMELINE_NAV_TEXTURE))
            } else if (clannad_remake::credits::texture_start()
                ..clannad_remake::credits::texture_start() + clannad_remake::credits::PHOTO_COUNT)
                .contains(&index)
            {
                Cow::Owned(clannad_remake::credits::photo_image(
                    index - clannad_remake::credits::texture_start(),
                )?)
            } else if let Some(bytes) = self.bytes[index] {
                // Decoded on this thread and dropped after upload. A background decode would
                // keep another full RGBA alive across frames; the Switch is already within
                // about 2 MiB of its limit, so that copy is not kept.
                Cow::Owned(image::load_from_memory(&clannad_remake::asset_data::load(bytes))?.to_rgba8())
            } else {
                Cow::Owned(image::RgbaImage::from_pixel(
                    1,
                    1,
                    image::Rgba([255, 255, 255, 255]),
                ))
            };
            self.groups[index] = Some(upload(device, queue, &self.layout, &self.sampler, &image));
            set_resident(index, true);
            // A full-size decode on the render thread is a dropped frame; the probe names it.
            probe(|| {
                format!(
                    "渲染线程同步解码全图 #{index} {} {:.1}ms",
                    self.artwork_paths.get(index).copied().flatten().unwrap_or(""),
                    decode_started.elapsed().as_secs_f64() * 1000.
                )
            });
        }
        let warm_wanted: Vec<usize> = WARM_FULL
            .lock()
            .map(|queue| queue.clone())
            .unwrap_or_default();
        let mut resident = self.groups.iter().filter(|g| g.is_some()).count();
        let limit = 24.max(used.len());
        if resident > limit {
            let mut candidates: Vec<_> = self
                .groups
                .iter()
                .enumerate()
                .filter(|(i, g)| g.is_some() && !used.contains(i) && !warm_wanted.contains(i))
                .map(|(i, _)| (self.last_used[i], i))
                .collect();
            candidates.sort_unstable();
            for (_, index) in candidates {
                self.groups[index] = None;
                set_resident(index, false);
                #[cfg(target_os = "horizon")]
                if index >= super::TV_ENDING_TEXTURE {
                    clannad_remake::movies::tv_forget(index - super::TV_ENDING_TEXTURE);
                }
                resident -= 1;
                if resident <= limit {
                    break;
                }
            }
        }
        Ok(())
    }
    /// Textures built in code on the render thread, never by the background decoder.
    fn decoded_in_code(index: usize) -> bool {
        #[cfg(target_os = "horizon")]
        if (super::TV_ENDING_TEXTURE
            ..super::TV_ENDING_TEXTURE + clannad_remake::movies::TV_FILM.pictures.len())
            .contains(&index)
        {
            return true;
        }
        index == super::TITLE_LETTERS_TEXTURE
            || (super::TIMELINE_NAV_TEXTURE..super::TIMELINE_NAV_TEXTURE + 3).contains(&index)
            || (clannad_remake::credits::texture_start()
                ..clannad_remake::credits::texture_start() + clannad_remake::credits::PHOTO_COUNT)
                .contains(&index)
    }

    /// Upload a finished background decode and start the next requested one.
    fn prepare_warm(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(warm) = &mut self.warm else {
            return;
        };
        while let Ok(WarmResult {
            index,
            image,
            decode_ms,
        }) = warm.results.try_recv()
        {
            warm.pending = None;
            match image {
                Ok(image) => {
                    if index < self.groups.len() && self.groups[index].is_none() {
                        let started = std::time::Instant::now();
                        self.groups[index] =
                            Some(upload(device, queue, &self.layout, &self.sampler, &image));
                        self.last_used[index] = self.frame;
                        set_resident(index, true);
                        let path = self.artwork_paths.get(index).copied().flatten();
                        probe(|| {
                            format!(
                                "全图后台解码 #{index} {} {}x{} 解码{decode_ms:.1}ms 上传{:.1}ms",
                                path.unwrap_or(""),
                                image.width(),
                                image.height(),
                                started.elapsed().as_secs_f64() * 1000.
                            )
                        });
                    }
                }
                Err(error) => {
                    probe(|| format!("全图后台解码失败 #{index}: {error}"));
                    warm.failed.insert(index);
                }
            }
        }
        let mut wanted = WARM_FULL.lock().unwrap_or_else(|e| e.into_inner());
        // Drop what is resident or cannot be decoded here, so `full_art_ready` reports it ready.
        let (groups, bytes) = (&self.groups, &self.bytes);
        wanted.retain(|&index| {
            index < groups.len()
                && groups[index].is_none()
                && !warm.failed.contains(&index)
                && !Self::decoded_in_code(index)
                && bytes[index].is_some()
        });
        if warm.pending.is_some() {
            return;
        }
        if let Some(&index) = wanted.first()
            && let Some(data) = self.bytes[index]
        {
            match warm.requests.try_send((index, data)) {
                Ok(()) => {
                    warm.pending = Some(index);
                    let path = self.artwork_paths.get(index).copied().flatten();
                    probe(|| format!("全图后台解码请求 #{index} {}", path.unwrap_or("")));
                }
                Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    warm.failed.insert(index);
                }
            }
        }
    }
    fn hd_texture(&self, quad: &Quad) -> Option<&HdTexture> {
        let hd = self.hd.as_ref()?;
        hd.textures.get(&hd.key(quad)?)
    }
    pub fn get(&self, quad: &Quad, presented: &mut Vec<PresentedArtwork>) -> &wgpu::BindGroup {
        let hd = self.hd_texture(quad);
        if (quad.tint[3] > 0. || quad.bottom_tint[3] > 0.)
            && (!quad.thumbnail || self.thumbnails.ready(quad.texture))
            && let Some(&Some(path)) = self.artwork_paths.get(quad.texture)
        {
            let variant = match hd {
                Some(texture) if texture.scale == 4 => "4x",
                Some(_) => "1x-pack",
                None => "standard",
            };
            let artwork = PresentedArtwork { path, variant };
            if !presented.contains(&artwork) {
                presented.push(artwork);
            }
        }
        if quad.thumbnail {
            return self.thumbnails.get(quad.texture);
        }
        hd.map(|texture| &texture.group).unwrap_or_else(|| {
            self.groups[quad.texture]
                .as_ref()
                .expect("current frame texture uploaded")
        })
    }
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    image: &RgbaImage,
) -> wgpu::BindGroup {
    let (width, height) = image.dimensions();
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("current artwork"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        image.as_raw(),
    );
    let view = texture.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("cached artwork"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}
