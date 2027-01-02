//! Bounded decoding: at most one speculative image. On larger devices
//! a second lane can serve a visible miss immediately after a jump.
use super::{Pack, upload};
use crate::render::ArtKey;
use anyhow::{Result, ensure};
use image::RgbaImage;
use std::{
    collections::HashMap,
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
    let scaled =
        |length: u32| ((u64::from(length) * u64::from(edge) / u64::from(largest)) as u32).max(1);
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
    /// Edge tier this entry was decoded at. A larger tier may serve a
    /// smaller request; a smaller entry is upgraded in place while it
    /// keeps being displayed, so zooming never blanks the layer.
    edge: u32,
    /// Transparent placeholder after a failed decode. It is retried
    /// with backoff (see `Cache::failures`) instead of staying blank
    /// for the rest of the page visit.
    failed: bool,
}

/// One decode request: artwork plus the edge tier its display size needs.
pub(super) type Request = (ArtKey, u32);

/// Retry delay in frames (~60 fps) after the nth consecutive failure:
/// 0.5 s, 2 s, 8 s, then every 30 s. A transient SD read error heals
/// on the same page; a permanently broken image costs one decode
/// attempt per half minute instead of occupying a lane every frame.
fn retry_delay(attempts: u32) -> u64 {
    [30, 120, 480, 1800][(attempts.saturating_sub(1) as usize).min(3)]
}

/// Scene cache budget: 80 MB as a full application; the pre-f51adcf2 48 MB in the .nro's
/// small applet heap, where the larger cache and title precache risked running out of memory.
pub(super) fn budget() -> usize {
    if clannad_remake::full_memory() { 80 << 20 } else { 48 << 20 }
}

/// Rough resident size of a 16:9 image decoded at this edge tier.
pub(super) fn est_bytes(edge: u32) -> usize {
    (edge as usize) * (edge as usize) * 9 / 4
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
    result: mpsc::Receiver<(ArtKey, Source, u32, Result<RgbaImage>)>,
    busy: Option<Request>,
}

impl Lane {
    fn new() -> Result<Self> {
        let (request, work) = mpsc::sync_channel::<(ArtKey, Source, u32)>(1);
        let (send, result) = mpsc::sync_channel(1);
        let after = clannad_remake::content::active().is_some();
        std::thread::Builder::new()
            .name("scene-decode".into())
            .spawn(move || {
                static LANE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
                let lane = LANE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                clannad_remake::tune_worker(1 + (lane & 1), 0b110, 0);
                clannad_remake::content::select(after);
                while let Ok((key, source, edge)) = work.recv() {
                    let image = source.decode(key, edge);
                    if send.send((key, source, edge, image)).is_err() {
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
    /// Prefetch keys not to retry until the frame stored here.
    cold: HashMap<ArtKey, u64>,
    /// Consecutive failures per key and the frame the next retry is due.
    failures: HashMap<ArtKey, (u32, u64)>,
    limit: usize,
}

fn next_request(
    active: &[Request],
    visible: &[Request],
    hints: &[Request],
    missing: impl Fn(&Request) -> bool,
    cold: &HashMap<ArtKey, u64>,
    now: u64,
) -> Option<(Request, bool)> {
    // Visible deferrable layers (settings/CG/music/save decoration) are
    // not speculation: they may use both lanes and are never cold-blocked.
    // Only off-screen prefetch hints are throttled to one lane / cold set,
    // and cold now expires so a failed hint retries with backoff.
    if let Some(&request) = active.iter().chain(visible).find(|r| missing(r)) {
        return Some((request, true));
    }
    hints
        .iter()
        .find(|r| cold.get(&r.0).is_none_or(|&until| until <= now) && missing(r))
        .map(|&request| (request, false))
}

/// Whether `request` still needs a decode that could actually run: not resident at (at least)
/// its edge tier, and its source is available (bytes for bundled art, a pack for original art).
/// One function for both the dispatch below and the precache reclaim, so they cannot drift.
fn decodable(
    entries: &HashMap<ArtKey, Entry>,
    pack: &Option<Arc<Pack>>,
    bytes: &[Option<clannad_remake::asset_data::AssetData>],
    request: &Request,
) -> bool {
    let (key, edge) = *request;
    let have = entries
        .get(&key)
        .is_some_and(|e| e.failed || e.edge >= edge);
    !have
        && match key {
            ArtKey::Bundled(i) => bytes.get(i).is_some_and(Option::is_some),
            ArtKey::Original(_) => pack.is_some(),
        }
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
            cold: HashMap::new(),
            failures: HashMap::new(),
            limit,
        })
    }

    /// (resident bytes, entries) for the Switch perf log.
    #[cfg_attr(not(target_os = "horizon"), allow(dead_code))]
    pub(super) fn stats(&self) -> (u64, usize) {
        let bytes = self.entries.values().map(|e| e.bytes as u64).sum();
        (bytes, self.entries.len())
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
        active: &[Request],
        visible: &[Request],
        hints: &[Request],
        precache: &[Request],
        reserve: usize,
        precache_parallel: bool,
        bytes: &[Option<clannad_remake::asset_data::AssetData>],
        now: u64,
    ) -> Result<bool> {
        if self.pack.as_ref().map(Arc::as_ptr) != pack.as_ref().map(Arc::as_ptr) {
            self.entries.retain(|k, _| matches!(k, ArtKey::Bundled(_)));
            self.pack.clone_from(pack);
            self.cold.clear();
            self.failures.clear();
        }
        let wanted = |key: &ArtKey, list: &[Request]| list.iter().any(|r| r.0 == *key);
        ensure!(
            self.pack.is_some() || !active.iter().any(|r| matches!(r.0, ArtKey::Original(_))),
            "当前画面需要原版图片目录"
        );
        self.cold.retain(|key, _| {
            (wanted(key, hints) || wanted(key, precache)) && !wanted(key, visible)
        });
        // A failed placeholder whose backoff has expired is dropped so
        // the request below re-decodes it on this same page visit.
        for request in active.iter().chain(visible).chain(hints).chain(precache) {
            if self.entries.get(&request.0).is_some_and(|e| e.failed)
                && self
                    .failures
                    .get(&request.0)
                    .is_none_or(|&(_, until)| until <= now)
            {
                self.entries.remove(&request.0);
            }
        }
        // At most one real GPU upload per frame. Prefer the displayed
        // shot; failures and placeholders do not consume the slot.
        self.lanes
            .sort_unstable_by_key(|lane| !lane.busy.is_some_and(|r| wanted(&r.0, active)));
        let mut uploaded = false;
        for lane in &mut self.lanes {
            if uploaded || lane.busy.is_none() {
                continue;
            }
            match lane.result.try_recv() {
                Ok((key, source, edge, image)) => {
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
                    if !same_pack {
                        continue;
                    }
                        let image = image.and_then(|image| {
                            ensure!(!image.is_empty(), "图片尺寸为空");
                            Ok(image)
                        });
                    let is_visible = wanted(&key, active) || wanted(&key, visible);
                    match image {
                            Ok(image) => {
                            self.failures.remove(&key);
                            // A small-tier result landing after a larger
                            // entry must not downgrade what is on screen.
                            if self
                                .entries
                                .get(&key)
                                .is_some_and(|e| !e.failed && e.edge >= edge)
                            {
                                continue;
                            }
                                self.entries.insert(
                                    key,
                                    Entry {
                                        bytes: image.as_raw().len(),
                                        used: now,
                                    edge,
                                    failed: false,
                                        group: upload(device, queue, layout, sampler, &image),
                                    },
                                );
                            uploaded = true;
                            }
                            Err(error) => {
                            let attempts = self.failures.get(&key).map_or(1, |&(n, _)| n + 1);
                            let until = now + retry_delay(attempts);
                            self.failures.insert(key, (attempts, until));
                            if is_visible {
                                if let ArtKey::Original(_) = key
                                    && let Some(pack) = &self.pack
                                {
                                    *pack.failure.lock().unwrap() = Some(format!("{error:#}"));
                                    return Ok(false);
                                }
                                // Placeholder now, retry after backoff:
                                // never a permanently blank layer.
                                let image = visible_image(key, Err(error), true)?;
                                self.entries.insert(
                                    key,
                                    Entry {
                                        bytes: image.as_raw().len(),
                                        used: now,
                                        edge,
                                        failed: true,
                                        group: upload(device, queue, layout, sampler, &image),
                                    },
                                );
                            } else {
                                self.cold.insert(key, until);
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    anyhow::bail!("场景解码线程已停止")
                }
            }
        }

        let mut resident = 0;
        for (key, entry) in &mut self.entries {
            resident += entry.bytes;
            if wanted(key, active) || wanted(key, visible) {
                entry.used = now;
            }
        }
        while resident > self.limit {
            let Some((&key, _)) = self
                .entries
                .iter()
                .filter(|(k, _)| !wanted(k, active) && !wanted(k, visible))
                .min_by_key(|(k, e)| {
                    let distance = visible
                        .iter()
                        .chain(hints)
                        .chain(precache)
                        .position(|r| r.0 == **k)
                        .unwrap_or(usize::MAX);
                    (std::cmp::Reverse(distance), e.used)
                })
            else {
                break;
            };
            resident -= self.entries.remove(&key).unwrap().bytes;
            if wanted(&key, hints) || wanted(&key, precache) {
                // Evicted hint: do not immediately re-decode into the
                // same full cache; revisit after a while.
                self.cold.entry(key).or_insert(now + retry_delay(4));
            }
        }
        // Budget dead zone: eviction above only runs past `limit`,
        // so with resident between cap and limit precache was
        // permanently blocked by stale art from earlier pages and
        // nothing ever made room. Reclaim oldest unprotected
        // entries (not active/visible/hints/precache) down to where
        // the first missing precache candidate fits under the cap.
        // "Missing" must match what dispatch below would really send:
        // a candidate with no bytes/pack, cold after a failure or an
        // eviction, or already decoding never dispatches, and counting
        // it cleared every unprotected entry on every frame (65afc89d).
        let first_edge = precache
            .iter()
            .find(|r| {
                decodable(&self.entries, &self.pack, bytes, r)
                    && self.cold.get(&r.0).is_none_or(|&until| until <= now)
                    && !self.lanes.iter().any(|l| l.busy.is_some_and(|b| b.0 == r.0))
            })
            .map(|r| r.1);
        if let Some(first_edge) = first_edge {
            let cap = self.limit.saturating_sub(reserve);
            let target = cap.saturating_sub(est_bytes(first_edge));
            while resident > target {
                let Some((key, _)) = self
                    .entries
                    .iter()
                    .filter(|(k, _)| {
                        !wanted(k, active)
                            && !wanted(k, visible)
                            && !wanted(k, hints)
                            && !wanted(k, precache)
                    })
                    .map(|(k, e)| (*k, e.used))
                    .min_by_key(|(_, used)| *used)
                else {
                    break;
                };
                resident -= self.entries.remove(&key).unwrap().bytes;
            }
        }
        let missing = |request: &Request| decodable(&self.entries, &self.pack, bytes, request);
        let ready = !active.iter().any(missing);
        while let Some(index) = self.lanes.iter().position(|lane| lane.busy.is_none()) {
            let in_flight = |request: &Request| {
                self.lanes
                    .iter()
                    .any(|l| l.busy.is_some_and(|r| r.0 == request.0))
            };
            let speculative = self
                .lanes
                .iter()
                .filter_map(|l| l.busy)
                .filter(|r| !wanted(&r.0, active) && !wanted(&r.0, visible))
                .count();
            // Never every lane: a decode in flight cannot be cancelled, so
            // one lane always stays free for the active/visible art a click
            // asks for next (starting the story from an idle title froze
            // the first frame behind two precache decodes). With two lanes
            // `precache_parallel` therefore changes nothing; it only
            // matters if a device ever gets more lanes.
            let limit = if precache_parallel { self.lanes.len().saturating_sub(1).max(1) } else { 1 };
            let speculating = speculative >= limit;
            // (precache in flight also counts: it is neither active
            // nor visible, so the check above already covers it.)
            let mut next = next_request(
                active,
                visible,
                if speculating { &[] } else { hints },
                |r| missing(r) && !in_flight(r),
                &self.cold,
                now,
            );
            if next.is_none() && !speculating {
                // Precache is the lowest tier and budget-gated: it may
                // only fill up to limit - reserve, so a long candidate
                // list cannot decode-and-evict in a loop or crowd out
                // active/visible art. Blocked candidates simply stay
                // listed and dispatch later when room frees up.
                let cap = self.limit.saturating_sub(reserve);
                next = next_request(&[], &[], precache, |r| {
                    missing(r) && !in_flight(r) && resident + est_bytes(r.1) <= cap
                }, &self.cold, now);
            }
            let Some(((key, edge), _)) = next else {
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
            self.lanes[index].busy = Some((key, edge));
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
    fn undecodable_precache_is_not_missing() {
        let entries = HashMap::new();
        let request = (ArtKey::Bundled(0), 1024);
        // No bytes: dispatch can never send it, so the reclaim must not wait for it either.
        assert!(!decodable(&entries, &None, &[None], &request));
        assert!(!decodable(&entries, &None, &[], &request));
        let bytes = [Some(clannad_remake::asset_data::embedded(b"png"))];
        assert!(decodable(&entries, &None, &bytes, &request));
    }

    #[test]
    fn est_bytes_matches_16_9_rgba() {
        assert_eq!(est_bytes(1024), 1024 * 576 * 4);
        assert!(est_bytes(1600) > 5 << 20 && est_bytes(1600) < 6 << 20);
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
        let [a, b, c] = [3, 4, 5].map(|i| (ArtKey::Bundled(i), 1600));
        let mut cold = HashMap::new();
        assert_eq!(
            next_request(&[a], &[], &[b], |_| true, &cold, 0),
            Some((a, true))
        );
        assert_eq!(
            next_request(&[a], &[], &[b], |r| *r != a, &cold, 0),
            Some((b, false))
        );
        assert_eq!(
            next_request(&[c], &[], &[], |_| true, &cold, 0),
            Some((c, true))
        );
        cold.insert(b.0, 100);
        // Cold hints wait out their backoff, then retry on the same page.
        assert_eq!(next_request(&[], &[], &[b], |_| true, &cold, 50), None);
        assert_eq!(
            next_request(&[], &[], &[b], |_| true, &cold, 100),
            Some((b, false))
        );
        assert_eq!(
            next_request(&[b], &[], &[], |_| true, &cold, 0),
            Some((b, true))
        );
        // Visible deferrable art ignores the prefetch cold set.
        assert_eq!(
            next_request(&[], &[b], &[], |_| true, &cold, 0),
            Some((b, true))
        );
        assert_eq!(retry_delay(1), 30);
        assert_eq!(retry_delay(2), 120);
        assert_eq!(retry_delay(9), 1800);
    }
}
