//! Upload only artwork used by the current frame; keep a small GPU cache.
use super::{
    PresentedArtwork, Quad, hd_art,
    original_art::{Key, Pack},
};
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
};
use wgpu::util::DeviceExt;
mod thumbnails;

const HD_CACHE_BYTES: u64 = 256 * 1024 * 1024;
const HD_PENDING_LIMIT: usize = 2;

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
        })
    }

    fn key(&self, quad: &Quad) -> Option<HdKey> {
        if self.edge == 0 || quad.original.is_some() || quad.standard_art || quad.thumbnail {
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
    picture_source: std::sync::Weak<crate::audio::sources::Sources>,
    movie: crate::movie_stream::Player,
    original_pack: Option<Arc<Pack>>,
    originals: HashMap<Key, (wgpu::BindGroup, usize, u64)>,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bytes: Vec<Option<clannad_remake::asset_data::AssetData>>,
    artwork_paths: Vec<Option<&'static str>>,
    groups: Vec<Option<wgpu::BindGroup>>,
    last_used: Vec<u64>,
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
        let count = bytes.len();
        Ok(Self {
            picture_source: Default::default(),
            movie: Default::default(),
            layout,
            sampler,
            bytes,
            hd: HdCache::new(hd_art::installed(), &sources),
            artwork_paths: sources,
            original_pack: None,
            originals: HashMap::new(),
            groups: (0..count).map(|_| None).collect(),
            last_used: vec![0; count],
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
        quads: &[Quad],
        original_pack: Option<&Arc<Pack>>,
        hd_enabled: bool,
        scale: f32,
    ) -> Result<()> {
        self.frame += 1;
        // The Switch: drop last frame's black TV placeholder so the real picture
        // replaces it. Original-art overrides are prepared alongside.
        #[cfg(target_os = "horizon")]
        if let Some(index) = self.tv_placeholder.take() {
            self.groups[index] = None;
        }
        self.prepare_originals(device, queue, quads, original_pack);
        self.thumbnails.prepare(device, queue, &self.layout, &self.sampler, quads, &self.bytes, self.frame);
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
            while let Ok((key, result)) = hd.results.try_recv() {
                hd.pending.remove(&key);
                match result {
                    Ok((image, scale)) if active.contains(&key) => {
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
            for (index, group) in self.groups.iter_mut().enumerate() {
                if super::original_art::required::picture(index).is_some() {
                    *group = None;
                }
            }
            self.picture_source = source_key;
        }
        if !quads.iter().any(|q| clannad_remake::movies::frame(q.texture).is_some()) {
            self.movie.stop();
        }
        let used: HashSet<_> = quads
            .iter()
            .filter(|quad| {
                !quad.thumbnail
                    && self.hd_texture(quad).is_none()
                    && quad
                        .original
                        .is_none_or(|k| !self.originals.contains_key(&k))
            })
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
            } else if let Some((id,frame)) = clannad_remake::movies::frame(index) {
                let sources=crate::audio::sources::current();
                let result=sources.original_path.as_deref()
                    .ok_or_else(||anyhow::anyhow!("需要原版影片目录"))
                    .and_then(|root| self.movie.image(root,id,frame));
                match result {
                    Ok(image)=>Cow::Owned(image),
                    Err(e)=>{
                        self.movie.stop();
                        crate::audio::sources::failed("movie",id,&e);
                        Cow::Owned(image::RgbaImage::new(1,1))
                    }
                }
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
        }
        let mut resident = self.groups.iter().filter(|g| g.is_some()).count();
        let limit = 24.max(used.len());
        if resident > limit {
            let mut candidates: Vec<_> = self
                .groups
                .iter()
                .enumerate()
                .filter(|(i, g)| g.is_some() && !used.contains(i))
                .map(|(i, _)| (self.last_used[i], i))
                .collect();
            candidates.sort_unstable();
            for (_, index) in candidates {
                self.groups[index] = None;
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
    fn prepare_originals(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        quads: &[Quad],
        original_pack: Option<&Arc<Pack>>,
    ) {
        if let Some(pack) = original_pack {
            if self
                .original_pack
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, pack))
            {
                self.originals.clear();
                self.original_pack = Some(pack.clone());
            }
            let active: HashSet<_> = quads.iter().filter_map(|q| q.original).collect();
            for &key in &active {
                if let Some((_, _, used)) = self.originals.get_mut(&key) {
                    *used = self.frame;
                    continue;
                }
                match pack.decode(key) {
                    Ok(image) => {
                        let group = upload(device, queue, &self.layout, &self.sampler, &image);
                        self.originals
                            .insert(key, (group, image.as_raw().len(), self.frame));
                    }
                    Err(error) => {
                        pack.failure
                            .lock()
                            .unwrap()
                            .get_or_insert_with(|| format!("{error:#}"));
                    }
                }
            }
            let mut bytes: usize = self.originals.values().map(|v| v.1).sum();
            if bytes > 64 << 20 {
                let mut old: Vec<_> = self
                    .originals
                    .iter()
                    .filter(|(k, _)| !active.contains(k))
                    .map(|(&k, v)| (k, v.2))
                    .collect();
                old.sort_by_key(|item| item.1);
                for (key, _) in old {
                    bytes -= self.originals.remove(&key).unwrap().1;
                    if bytes <= 64 << 20 {
                        break;
                    }
                }
            }
        } else {
            self.original_pack = None;
            self.originals.clear();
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
            let variant = if quad
                .original
                .is_some_and(|k| self.originals.contains_key(&k))
            {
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
        if let Some((group, _, _)) = quad.original.and_then(|k| self.originals.get(&k)) {
            return group;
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
