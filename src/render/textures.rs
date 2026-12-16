//! Upload only artwork used by the current frame; keep a small GPU cache.
use super::{
    PresentedArtwork, Quad, hd_art,
    ArtKey, Frame, original_art::Pack,
};
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
};
use wgpu::util::DeviceExt;
mod scene;
mod thumbnails;

// Keep one decode in flight per worker. A jump replaces all future requests.
const HD_PENDING_LIMIT: usize = 1;

fn low_memory() -> bool {
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|info| {
        info.lines().find_map(|line| {
            line.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok()
        })
    }).is_some_and(|kib| kib < 6 * 1024 * 1024)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct HdKey {
    entry: usize,
    edge: u32,
}

struct HdTexture {
    group: wgpu::BindGroup,
    scale: u32,
    bytes: u64,
    last_used: u64,
}

struct HdCache {
    pack: Arc<hd_art::Pack>,
    entries: Vec<Option<usize>>,
    requests: mpsc::Sender<HdKey>,
    results: mpsc::Receiver<(HdKey, Result<(RgbaImage, u32)>)>,
    pending: HashSet<HdKey>,
    unavailable: HashSet<usize>,
    textures: HashMap<HdKey, HdTexture>,
    edge: u32,
    budget: u64,
}

impl HdCache {
    fn new(pack: Arc<hd_art::Pack>, sources: &[Option<&str>]) -> Option<Self> {
        // The Switch loads no HD pack: no worker thread, no entry table.
        #[cfg(target_os = "horizon")]
        {
            let _ = (&pack, sources);
            return None;
        }
        #[allow(unreachable_code)]
        let worker = Arc::clone(&pack);
        let (requests, work) = mpsc::channel::<HdKey>();
        let (completed, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("hd-artwork".into())
            .spawn(move || {
                while let Ok(key) = work.recv() {
                    if completed
                        .send((key, worker.decode(key.entry, key.edge)))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            entries: sources
                .iter()
                .map(|source| source.and_then(|path| pack.entry(path)))
                .collect(),
            pack,
            requests,
            results,
            pending: HashSet::new(),
            unavailable: HashSet::new(),
            textures: HashMap::new(),
            edge: 0,
            budget: if low_memory() { 96 << 20 } else { 256 << 20 },
        })
    }

    fn key(&self, quad: &Quad) -> Option<HdKey> {
        if self.edge == 0 || quad.original.is_some() || quad.standard_art || quad.thumbnail {
            return None;
        }
        self.texture_key(quad.texture)
    }

    fn texture_key(&self, index: usize) -> Option<HdKey> {
        if self.edge == 0 { return None; }
        Some(HdKey {
            entry: self.entries.get(index).copied().flatten()?,
            edge: self.edge,
        })
    }

    fn trim(&mut self, active: &HashSet<HdKey>) {
        let mut resident: u64 = self.textures.values().map(|texture| texture.bytes).sum();
        if resident <= self.budget {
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
            if resident <= self.budget {
                break;
            }
        }
    }
}

pub(super) struct TextureCache {
    picture_source: std::sync::Weak<crate::audio::sources::Sources>,
    movie: Option<crate::movie_stream::Playback>,
    movie_frame: Option<wgpu::BindGroup>,
    scene: scene::Cache,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bytes: Vec<Option<clannad_remake::asset_data::AssetData>>,
    artwork_paths: Vec<Option<&'static str>>,
    // Only resident UI and video frames belong here. Do not scan all the
    // possible frame indices on every draw.
    groups: HashMap<usize, (wgpu::BindGroup, u64)>,
    frame: u64,
    hd: Option<HdCache>,
    thumbnails: thumbnails::Cache,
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
        Ok(Self {
            picture_source: Default::default(),
            movie: None,
            movie_frame: None,
            layout,
            sampler,
            bytes,
            hd: HdCache::new(hd_art::installed(), &sources),
            artwork_paths: sources,
            scene: scene::Cache::new(if low_memory() { 48 << 20 } else { 128 << 20 })?,
            groups: HashMap::new(),
            frame: 0,
            thumbnails: thumbnails::Cache::new()?,
            #[cfg(target_os = "horizon")]
            tv_placeholder: None,
        })
    }
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Frame,
        scale: f32,
    ) -> Result<bool> {
        self.frame += 1;
        let quads = &frame.quads;
        let hd_enabled = frame.hd_art;
        // The Switch: drop last frame's black TV placeholder so the real
        // picture replaces it.
        #[cfg(target_os = "horizon")]
        if let Some(index) = self.tv_placeholder.take() {
            self.groups.remove(&index);
        }        self.thumbnails.prepare(device, queue, &self.layout, &self.sampler, quads, &self.bytes, self.frame);
        let current = hd_art::installed();
        if self.hd.as_ref().is_some_and(|hd| !Arc::ptr_eq(&hd.pack, &current)) {
            self.hd = HdCache::new(current, &self.artwork_paths);
        }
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
            let upcoming = frame.upcoming.iter().take(if frame.fast_forward { 0 } else { 2 }).filter_map(|key| match key {
                ArtKey::Bundled(i) => hd.texture_key(*i),
                ArtKey::Original(_) => None,
            }).collect::<Vec<_>>();
            while let Ok((key, result)) = hd.results.try_recv() {
                hd.pending.remove(&key);
                match result {
                    Ok((image, scale)) if active.contains(&key) || upcoming.contains(&key) => {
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
                                scale,
                                last_used: self.frame,
                            },
                        );
                    }
                    Ok(_) => {}
                    Err(_) if !active.contains(&key) && !upcoming.contains(&key) => {}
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
            // Reserve enough space for one more worst-case texture. If the
            // visible set already fills the budget, keep standard art for the rest.
            let visible_bytes: u64 = active.iter().filter_map(|k| hd.textures.get(k)).map(|t| t.bytes).sum();
            let request_room = visible_bytes + u64::from(hd.edge).pow(2) * 4 <= hd.budget;
            let mut keys: Vec<_> = quads.iter().filter_map(|q| hd.key(q)).collect();
            if request_room && hd.textures.iter()
                .filter(|(k, _)| active.contains(k) || upcoming.contains(k))
                .map(|(_, t)| t.bytes).sum::<u64>() + u64::from(hd.edge).pow(2) * 4 <= hd.budget
            {
                keys.extend(upcoming);
            }
            for key in keys {
                if let Some(texture) = hd.textures.get_mut(&key) {
                    texture.last_used = self.frame;
                } else if !frame.fast_forward && request_room && hd.pending.len() < HD_PENDING_LIMIT
                    && !hd.unavailable.contains(&key.entry)
                    && hd.pending.insert(key)
                {
                    if hd.requests.send(key).is_err() {
                        hd.pending.remove(&key);
                        hd.unavailable.insert(key.entry);
                    }
                }
            }
        }
        // Discard placeholders from setup and textures from a previous installation.
        let picture_source = crate::audio::sources::current();
        let source_key = std::sync::Arc::downgrade(&picture_source);
        if !self.picture_source.ptr_eq(&source_key) {
            self.groups.retain(|&i, _| super::original_art::required::picture(i).is_none());
            self.picture_source = source_key;
            self.movie = None;
            self.movie_frame = None;
        }
        if !quads.iter().any(|q| clannad_remake::movies::frame(q.texture).is_some()) {
            self.movie = None;
            self.movie_frame = None;
        }
        let mut active = Vec::new();
        let mut hints = Cow::Borrowed(frame.upcoming.as_slice());
        for q in quads {
            if q.thumbnail {
                // Reuse the bounded scene cache for large cards. Selected
                // artwork is already first in hints, ordinary cards never
                // join the set of images required to present this frame.
                if frame.refine_thumbnails && thumbnails::needs_detail(q, scale)
                    && let Some(key) = self.scene_key(q)
                    && !hints.contains(&key)
                {
                    hints.to_mut().push(key);
                }
                continue;
            }
            if self.hd_texture(q).is_none()
                && let Some(key) = self.scene_key(q)
            {
                // A dialog is usable before its decorative portrait arrives.
                // A real scene using the same sprite must still wait for it.
                if q.fixed_in_menu {
                    hints.to_mut().push(key);
                } else {
                    active.push(key);
                }
            }
        }
        if !self.scene.prepare(
            device, queue, &self.layout, &self.sampler, &frame.original_pack,
            &active, &hints, &self.bytes, self.frame,
        )? {
            return Ok(false);
        }
        let used: HashSet<_> = quads
            .iter()
            .filter(|quad| {
                !quad.thumbnail
                    && self.hd_texture(quad).is_none()
                    && self.scene_key(quad).is_none()
            })
            .map(|quad| quad.texture)
            .collect();
        for &index in &used {
            ensure!(
                index < self.bytes.len(),
                "Invalid artwork texture index {index}"
            );
            if let Some((id, frame)) = clannad_remake::movies::frame(index) {
                if self.movie.as_ref().is_none_or(|m| m.id != id) {
                    self.movie_frame = None;
                    self.movie = match crate::movie_stream::Playback::start(id, picture_source.clone()) {
                        Ok(movie) => Some(movie),
                        Err(error) => {
                            crate::audio::sources::failed("movie", id, &error);
                            None
                        }
                    };
                }
                if let Some(movie) = &mut self.movie {
                    if movie.rewound(frame) {
                        self.movie_frame = None;
                    }
                    match movie.poll(frame) {
                        Ok(Some(image)) => self.movie_frame = Some(upload(
                            device, queue, &self.layout, &self.sampler, &image,
                        )),
                        Ok(None) => {}
                        Err(error) => crate::audio::sources::failed("movie", id, &error),
                    }
                }
                // Keep the last completed frame while the script clock advances.
                let view = self.movie_frame.get_or_insert_with(|| upload(
                    device, queue, &self.layout, &self.sampler, &RgbaImage::new(1, 1),
                ));
                self.groups.insert(index, (view.clone(), self.frame));
                continue;
            }
            if let Some((_, last_used)) = self.groups.get_mut(&index) {
                *last_used = self.frame;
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
                self.groups.insert(index, (upload(device, queue, &self.layout, &self.sampler, &image), self.frame));
                continue;
            }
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
            } else if cfg!(target_os = "horizon") && self.bytes[index].is_some() {
                // The data package carries this picture (the title logo among
                // them). The required-original branch below used to shadow it:
                // with no original directory on the console it produced a 1x1
                // transparent image, so the logo never showed. Prefer the
                // packaged bytes whenever they exist.
                let bytes = self.bytes[index].unwrap();
                Cow::Owned(image::load_from_memory(&clannad_remake::asset_data::load(bytes))?.to_rgba8())
            } else if let Some(picture) = super::original_art::required::picture(index) {
                if picture_source.original_path.is_none() {
                    Cow::Owned(image::RgbaImage::new(1, 1))
                } else {
                    Cow::Owned(super::original_art::required::decode(&picture_source, picture)
                        .unwrap_or_else(|error| {
                            crate::audio::sources::failed("picture", picture.id, &error);
                            // Fall back to the packaged bytes rather than a
                            // transparent pixel when the original decode fails.
                            self.bytes[index]
                                .and_then(|bytes| {
                                    image::load_from_memory(
                                        &clannad_remake::asset_data::load(bytes),
                                    )
                                    .ok()
                                })
                                .map(|image| image.to_rgba8())
                                .unwrap_or_else(|| image::RgbaImage::new(1, 1))
                        }))
                }
            } else if let Some(bytes) = self.bytes[index] {
                if index >= super::TV_ENDING_TEXTURE {
                    // Horizon bytes are bank slots resolved on demand;
                    // desktop bytes are the embedded JPEG frames.
                    #[cfg(target_os = "horizon")]
                    let frame_bytes = clannad_remake::asset_data::load(bytes);
                    #[cfg(not(target_os = "horizon"))]
                    let frame_bytes = bytes.to_vec();
                    Cow::Owned(clannad_remake::movies::decode_tv_frame(&frame_bytes).unwrap_or_else(|error| {
                        eprintln!("TV ending texture {index}: {error}");
                        RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
                    }))
                } else {
                    #[cfg(target_os = "horizon")]
                    let loaded = clannad_remake::asset_data::load(bytes);
                    #[cfg(not(target_os = "horizon"))]
                    let loaded = bytes.to_vec();
                    Cow::Owned(image::load_from_memory(&loaded)?.into_rgba8())
                }            } else {
                Cow::Owned(image::RgbaImage::from_pixel(
                    1,
                    1,
                    image::Rgba([255, 255, 255, 255]),
                ))
            };
            let group = upload(device, queue, &self.layout, &self.sampler, &image);
            self.groups.insert(index, (group, self.frame));
        }
        // Movies are sequential. Keeping 24 old 720p frames would pin another 84 MiB.
        self.groups.retain(|&index, _| {
            used.contains(&index) || (index < super::TV_ENDING_TEXTURE
                && clannad_remake::movies::frame(index).is_none())
        });
        let limit = 24.max(used.len());
        if self.groups.len() > limit {
            let mut candidates: Vec<_> = self
                .groups
                .iter()
                .filter(|(i, _)| !used.contains(i))
                .map(|(&i, &(_, last_used))| (last_used, i))
                .collect();
            candidates.sort_unstable();
            for (_, index) in candidates.into_iter().take(self.groups.len() - limit) {
                self.groups.remove(&index);
                #[cfg(target_os = "horizon")]
                if index >= super::TV_ENDING_TEXTURE {
                    clannad_remake::movies::tv_forget(index - super::TV_ENDING_TEXTURE);
                }            }
        }
        Ok(true)
    }

    fn scene_key(&self, quad: &Quad) -> Option<ArtKey> {
        if let Some(key) = quad.original {
            return Some(ArtKey::Original(key));
        }
        let i = quad.texture;
        (i != super::TITLE_BACKGROUND_TEXTURE
            && self.artwork_paths.get(i)?.is_some()
            && self.bytes.get(i)?.is_some()).then_some(ArtKey::Bundled(i))
    }
    fn hd_texture(&self, quad: &Quad) -> Option<&HdTexture> {
        let hd = self.hd.as_ref()?;
        hd.textures.get(&hd.key(quad)?)
    }
    pub fn get(&self, quad: &Quad, presented: &mut Vec<PresentedArtwork>) -> Option<&wgpu::BindGroup> {
        let hd = self.hd_texture(quad);
        let detail = quad.thumbnail.then(|| self.scene.get(ArtKey::Bundled(quad.texture))).flatten();
        let group = if quad.thumbnail {
            detail.unwrap_or_else(|| self.thumbnails.get(quad.texture))
        } else if let Some(texture) = hd {
            &texture.group
        } else if let Some(key) = self.scene_key(quad) {
            let group = self.scene.get(key);
            debug_assert!(group.is_some() || quad.fixed_in_menu);
            group?
        } else {
            &self.groups[&quad.texture].0
        };
        if (quad.tint[3] > 0. || quad.bottom_tint[3] > 0.)
            && (!quad.thumbnail || detail.is_some() || self.thumbnails.ready(quad.texture))
            && let Some(&Some(path)) = self.artwork_paths.get(quad.texture)
        {
            let variant = if quad.original.is_some() {
                "original"
            } else {
                match hd {
                    Some(texture) if texture.scale == 4 => "4x",
                    Some(texture) if texture.scale == 2 => "2x",
                    Some(_) => "1x-pack",
                    None => "standard",
                }
            };
            let artwork = PresentedArtwork { path, variant };
            if !presented.contains(&artwork) {
                presented.push(artwork);
            }
        }
        Some(group)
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
