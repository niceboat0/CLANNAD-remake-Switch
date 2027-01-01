//! Bounded decoding: at most one speculative image. On larger devices
//! a second lane can serve a visible miss immediately after a jump.
use super::{Pack, upload};
use crate::render::ArtKey;
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, mpsc},
};

enum Source {
    Bundled(clannad_remake::asset_data::AssetData),
    Original(Arc<Pack>),
}

impl Source {
    fn decode(&self, key: ArtKey, edge: u32) -> Result<RgbaImage> {
        let image = match (self, key) {
            (Self::Bundled(bytes), ArtKey::Bundled(index)) => {
                let image = match super::hd_art::patch::image(index) {
                    Some(image) => image,
                    None => {
                        let data = clannad_remake::asset_data::load(*bytes);
                        clannad_remake::content::decode_texture(index, data.as_ref())?
                    }
                };
                Ok(image.into_rgba8())
            }
            (Self::Original(pack), ArtKey::Original(key)) => pack.decode(key),
            _ => anyhow::bail!("图片来源不匹配"),
        }?;
        Ok(fit_edge(image, edge))
    }
}

/// Standard art ships at 2x; decoding and uploading it whole wastes GPU
/// memory (a 2560x1440 background is ~14.7 MB, so the 48 MB cache holds
/// about three and lookahead prefetch thrashes). Shrink on the decode
/// worker to the viewport edge tier before upload.
fn fit_edge(image: RgbaImage, edge: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    let largest = width.max(height);
    if edge == 0 || largest <= edge {
        return image;
    }
    let scaled = |length: u32| ((u64::from(length) * u64::from(edge) / u64::from(largest)) as u32).max(1);
    image::imageops::resize(
        &image,
        scaled(width),
        scaled(height),
        image::imageops::FilterType::Triangle,
    )
}

struct Entry {
    group: wgpu::BindGroup,
    bytes: usize,
    used: u64,
}

fn visible_image(key: ArtKey, image: Result<RgbaImage>, visible: bool) -> Result<RgbaImage> {
    // Keep prefetch failures retryable and route original-art errors back
    // through the existing UI that switches the player to the remake.
    match key {
        ArtKey::Bundled(index) if visible => Ok(super::artwork_or_placeholder(index, image)),
        _ => image,
    }
}

struct Lane {
    request: mpsc::SyncSender<(ArtKey, Source, u32)>,
    result: mpsc::Receiver<(ArtKey, Source, Result<RgbaImage>)>,
    busy: Option<ArtKey>,
}

impl Lane {
    fn new() -> Result<Self> {
        let (request, work) = mpsc::sync_channel::<(ArtKey, Source, u32)>(1);
        let (send, result) = mpsc::sync_channel(1);
        let after = clannad_remake::content::active().is_some();
        std::thread::Builder::new()
            .name("scene-decode".into())
            .spawn(move || {
                clannad_remake::content::select(after);
                while let Ok((key, source, edge)) = work.recv() {
                    let image = source.decode(key, edge);
                    if send.send((key, source, image)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            request,
            result,
            busy: None,
        })
    }
}

pub(super) struct Cache {
    lanes: Vec<Lane>,
    pack: Option<Arc<Pack>>,
    entries: HashMap<ArtKey, Entry>,
    cold: HashSet<ArtKey>,
    limit: usize,
}

fn next_request(
    active: &[ArtKey],
    visible: &[ArtKey],
    hints: &[ArtKey],
    missing: impl Fn(&ArtKey) -> bool,
    cold: &HashSet<ArtKey>,
) -> Option<(ArtKey, bool)> {
    // Visible deferrable layers (settings/CG/music/save decoration) are
    // not speculation: they may use both lanes and are never cold-blocked.
    // Only off-screen prefetch hints are throttled to one lane / cold set.
    if let Some(&key) = active.iter().chain(visible).find(|k| missing(k)) {
        return Some((key, true));
    }
    hints
        .iter()
        .find(|k| !cold.contains(k) && missing(k))
        .map(|&key| (key, false))
}

impl Cache {
    pub(super) fn new(limit: usize) -> Result<Self> {
        // Always two lanes: one may be busy with a speculative hint, the
        // other must still serve a visible miss immediately after a jump
        // instead of freezing presentation until the hint finishes.
        let mut lanes = vec![Lane::new()?];
        if let Ok(lane) = Lane::new() {
            lanes.push(lane);
        }
        Ok(Self {
            lanes,
            pack: None,
            entries: HashMap::new(),
            cold: HashSet::new(),
            limit,
        })
    }

    pub(super) fn get(&self, key: ArtKey) -> Option<&wgpu::BindGroup> {
        self.entries.get(&key).map(|entry| &entry.group)
    }

    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        pack: &Option<Arc<Pack>>,
        active: &[ArtKey],
        visible: &[ArtKey],
        hints: &[ArtKey],
        bytes: &[Option<clannad_remake::asset_data::AssetData>],
        now: u64,
        edge: u32,
    ) -> Result<bool> {
        if self.pack.as_ref().map(Arc::as_ptr) != pack.as_ref().map(Arc::as_ptr) {
            self.entries.retain(|k, _| matches!(k, ArtKey::Bundled(_)));
            self.pack.clone_from(pack);
            self.cold.clear();
        }
        ensure!(
            self.pack.is_some() || !active.iter().any(|k| matches!(k, ArtKey::Original(_))),
            "当前画面需要原版图片目录"
        );
        self.cold.retain(|key| hints.contains(key) && !visible.contains(key));
        // At most one GPU upload per frame. Prefer the displayed shot.
        self.lanes
            .sort_unstable_by_key(|lane| !lane.busy.is_some_and(|k| active.contains(&k)));
        for lane in &mut self.lanes {
            if lane.busy.is_none() {
                continue;
            }
            match lane.result.try_recv() {
                Ok((key, source, image)) => {
                    lane.busy = None;
                    let same_pack = match source {
                        Source::Original(p) => {
                            self.pack.as_ref().is_some_and(|pack| Arc::ptr_eq(pack, &p))
                        }
                        Source::Bundled(_) => true,
                    };
                    // Keep finished decodes even if the user already moved on:
                    // discarding them made one-frame prewarm useless and fast
                    // CG/music/settings switching re-decode from zero.
                    if same_pack {
                        let image = image.and_then(|image| {
                            ensure!(!image.is_empty(), "图片尺寸为空");
                            Ok(image)
                        });
                        match visible_image(key, image, active.contains(&key) || visible.contains(&key)) {
                            Ok(image) => {
                                self.entries.insert(
                                    key,
                                    Entry {
                                        bytes: image.as_raw().len(),
                                        used: now,
                                        group: upload(device, queue, layout, sampler, &image),
                                    },
                                );
                            }
                            Err(_) if !active.contains(&key) && !visible.contains(&key) => {
                                self.cold.insert(key);
                            }
                            Err(error) => {
                                if let ArtKey::Original(_) = key
                                    && let Some(pack) = &self.pack
                                {
                                    *pack.failure.lock().unwrap() = Some(format!("{error:#}"));
                                    return Ok(false);
                                }
                                return Err(error);
                            }
                        }
                    }
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("场景解码线程已停止"),
            }
        }

        let mut resident = 0;
        for (key, entry) in &mut self.entries {
            resident += entry.bytes;
            if active.contains(key) || visible.contains(key) {
                entry.used = now;
            }
        }
        while resident > self.limit {
            let Some((&key, _)) = self
                .entries
                .iter()
                .filter(|(k, _)| !active.contains(k) && !visible.contains(k))
                .min_by_key(|(k, e)| {
                    let distance = visible.iter().chain(hints).position(|h| h == *k).unwrap_or(usize::MAX);
                    (std::cmp::Reverse(distance), e.used)
                })
            else {
                break;
            };
            resident -= self.entries.remove(&key).unwrap().bytes;
            if hints.contains(&key) {
                self.cold.insert(key);
            }
        }
        let missing = |k: &ArtKey| {
            !self.entries.contains_key(k)
                && match *k {
                    ArtKey::Bundled(i) => bytes.get(i).is_some_and(Option::is_some),
                    ArtKey::Original(_) => self.pack.is_some(),
                }
        };
        let ready = !active.iter().any(missing);
        while let Some(index) = self.lanes.iter().position(|lane| lane.busy.is_none()) {
            let in_flight = |k: &ArtKey| self.lanes.iter().any(|l| l.busy == Some(*k));
            let speculating = self
                .lanes
                .iter()
                .filter_map(|l| l.busy)
                .any(|k| !active.contains(&k) && !visible.contains(&k));
            let Some((key, _)) = next_request(
                active,
                visible,
                if speculating { &[] } else { hints },
                |k| missing(k) && !in_flight(k),
                &self.cold,
            ) else {
                break;
            };
            let source = match key {
                ArtKey::Bundled(i) => Source::Bundled(bytes[i].unwrap()),
                ArtKey::Original(_) => Source::Original(self.pack.as_ref().unwrap().clone()),
            };
            self.lanes[index]
                .request
                .try_send((key, source, edge))
                .map_err(|_| anyhow::anyhow!("无法提交场景解码任务"))?;
            self.lanes[index].busy = Some(key);
        }
        Ok(ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_scene_layer_only_falls_back_when_visible() {
        let key = ArtKey::Bundled(6);
        let broken = || -> Result<RgbaImage> {
            Ok(image::load_from_memory(b"truncated image")?.into_rgba8())
        };
        assert!(visible_image(key, broken(), false).is_err());
        let placeholder = visible_image(key, broken(), true).unwrap();
        assert_eq!(placeholder.dimensions(), (1, 1));
        assert_eq!(placeholder.get_pixel(0, 0)[3], 0);
        let good = RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]));
        assert_eq!(visible_image(key, Ok(good.clone()), true).unwrap(), good);
    }

    #[test]
    fn fit_edge_shrinks_oversized_art_to_viewport_tier() {
        let image = RgbaImage::from_pixel(2560, 1440, image::Rgba([9, 8, 7, 255]));
        assert_eq!(fit_edge(image.clone(), 1600).dimensions(), (1600, 900));
        assert_eq!(fit_edge(image.clone(), 4096).dimensions(), (2560, 1440));
        assert_eq!(fit_edge(image, 0).dimensions(), (2560, 1440));
    }

    #[test]
    fn visible_first_and_no_stale_prefetch_after_a_jump() {
        let [a, b, c] = [3, 4, 5].map(ArtKey::Bundled);
        let mut cold = HashSet::new();
        assert_eq!(next_request(&[a], &[], &[b], |_| true, &cold), Some((a, true)));
        assert_eq!(
            next_request(&[a], &[], &[b], |k| *k != a, &cold),
            Some((b, false))
        );
        assert_eq!(next_request(&[c], &[], &[], |_| true, &cold), Some((c, true)));
        cold.insert(b);
        assert_eq!(next_request(&[], &[], &[b], |_| true, &cold), None);
        assert_eq!(next_request(&[b], &[], &[], |_| true, &cold), Some((b, true)));
        // Visible deferrable art ignores the prefetch cold set.
        assert_eq!(next_request(&[], &[b], &[], |_| true, &cold), Some((b, true)));
    }
}
