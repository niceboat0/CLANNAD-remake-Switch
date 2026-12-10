//! Background reads of the save slots (the Switch).
//!
//! The save page used to read and parse every save on the render thread when it opened: a
//! directory listing, each of the 80 slot files read whole to find the newest one (a save
//! carries its whole history, often megabytes), then the eight visible saves parsed again in
//! full. Loading a slot parsed the same file three more times. Here one worker thread reads a
//! slot once into the few fields a card needs ([`Light`]) and, for a slot about to load, the
//! whole snapshot, while the page is drawn from what is already known.
use clannad_remake::direction::PlaybackSnapshot;
use clannad_remake::story::Snapshot;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Instant, SystemTime};

/// What a card needs from a save. Everything else (the history and its stage snapshots, the
/// bulk of the file) is skipped while parsing instead of being built and thrown away.
#[derive(Deserialize, Clone)]
pub(super) struct Light {
    pub version: u32,
    pub story_id: String,
    pub node_id: String,
    #[serde(default)]
    pub direction: Option<PlaybackSnapshot>,
    #[serde(default)]
    pub saved_at: Option<u64>,
}

impl Light {
    /// A snapshot with only what the card reads; the history stays empty.
    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            version: self.version,
            story_id: self.story_id.clone(),
            node_id: self.node_id.clone(),
            history: Vec::new(),
            review: false,
            direction: self.direction.clone(),
            direction_history: Vec::new(),
            direction_pending: None,
            timeline_visit: None,
            saved_at: self.saved_at,
        }
    }
}

/// File identity used to tell a changed save from a cached one. The console's save data
/// reports no modification time, so the length is part of it, and our own writes invalidate
/// their slot directly (`Ui::update_archive_slot`).
pub(super) type Stamp = (u64, Option<SystemTime>);

pub(super) enum Done {
    /// Slots present in the directory at the start of a scan.
    Listed(HashSet<usize>),
    /// A slot read (or re-read because it changed). `None`: present but unreadable.
    Meta {
        slot: usize,
        stamp: Stamp,
        light: Option<Box<Light>>,
    },
    /// A slot whose stamp still matches what the page has cached.
    Unchanged(usize),
    /// A cached slot whose file is gone.
    Missing(usize),
    /// The scan has reported every slot.
    Scanned { millis: f64, read: usize },
    /// The whole snapshot of a slot about to load.
    Full {
        slot: usize,
        snapshot: Result<Snapshot, String>,
    },
}

enum Job {
    Scan {
        dir: PathBuf,
        slots: std::ops::RangeInclusive<usize>,
        known: HashMap<usize, Stamp>,
    },
    Full {
        slot: usize,
        path: PathBuf,
    },
}

pub(super) struct Worker {
    jobs: mpsc::Sender<Job>,
    pub(super) done: mpsc::Receiver<Done>,
}

fn probe(stage: impl FnOnce() -> String) {
    if clannad_remake::archive_probe::active() {
        clannad_remake::archive_probe::mark(&stage());
    }
}

pub(super) fn stamp_of(path: &std::path::Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then(|| (meta.len(), meta.modified().ok()))
}

pub(super) fn read_light(path: &std::path::Path, slot: usize) -> Option<Box<Light>> {
    let started = Instant::now();
    let raw = std::fs::read(path).ok()?;
    let read_ms = started.elapsed().as_secs_f64() * 1000.;
    if raw.len() as u64 > clannad_remake::persistence::MAX_SAVE_BYTES {
        return None;
    }
    let light = serde_json::from_slice::<Light>(&raw).ok().map(Box::new);
    probe(|| {
        format!(
            "存档 {slot:02} 元数据：{:.1}KB 读取{read_ms:.1}ms 解析{:.1}ms{}",
            raw.len() as f64 / 1024.,
            started.elapsed().as_secs_f64() * 1000. - read_ms,
            if light.is_some() { "" } else { "（不可用）" }
        )
    });
    light
}

fn read_full(path: &std::path::Path, slot: usize) -> Result<Snapshot, String> {
    let started = Instant::now();
    let snapshot = clannad_remake::persistence::read_snapshot(path).map_err(|e| e.to_string());
    probe(|| {
        format!(
            "存档 {slot:02} 完整快照后台读取+解析 {:.1}ms{}",
            started.elapsed().as_secs_f64() * 1000.,
            if snapshot.is_ok() { "" } else { "（失败）" }
        )
    });
    snapshot
}

impl Worker {
    pub(super) fn spawn() -> Option<Self> {
        let (jobs, work) = mpsc::channel::<Job>();
        let (send, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("save-prefetch".into())
            .stack_size(1 << 20)
            .spawn(move || {
                #[cfg(target_os = "horizon")]
                clannad_remake::switch::pin_current_thread(2);
                let mut queued: Option<Job> = None;
                loop {
                    let job = match queued.take() {
                        Some(job) => job,
                        None => match work.recv() {
                            Ok(job) => job,
                            Err(_) => return,
                        },
                    };
                    match job {
                        Job::Full { slot, path } => {
                            let snapshot = read_full(&path, slot);
                            if send.send(Done::Full { slot, snapshot }).is_err() {
                                return;
                            }
                        }
                        Job::Scan { dir, slots, known } => {
                            let started = Instant::now();
                            let mut present = HashSet::new();
                            if let Ok(entries) = std::fs::read_dir(&dir) {
                                for entry in entries.flatten() {
                                    if let Some(slot) = entry
                                        .file_name()
                                        .to_str()
                                        .and_then(|n| n.strip_prefix("slot-"))
                                        .and_then(|n| n.strip_suffix(".json"))
                                        .and_then(|n| n.parse::<usize>().ok())
                                    {
                                        present.insert(slot);
                                    }
                                }
                            }
                            probe(|| {
                                format!(
                                    "存档目录列出：{} 个文件 {:.1}ms",
                                    present.len(),
                                    started.elapsed().as_secs_f64() * 1000.
                                )
                            });
                            if send.send(Done::Listed(present.clone())).is_err() {
                                return;
                            }
                            let mut read = 0;
                            // Newest numbers first is a guess, but a cheap one: players tend
                            // to fill slots in order.
                            for slot in slots.clone().rev() {
                                // A load waiting on its snapshot goes ahead of the scan.
                                while let Ok(job) = work.try_recv() {
                                    match job {
                                        Job::Full { slot, path } => {
                                            let snapshot = read_full(&path, slot);
                                            if send.send(Done::Full { slot, snapshot }).is_err() {
                                                return;
                                            }
                                        }
                                        scan @ Job::Scan { .. } => queued = Some(scan),
                                    }
                                }
                                let message = if !present.contains(&slot) {
                                    if !known.contains_key(&slot) {
                                        continue;
                                    }
                                    Done::Missing(slot)
                                } else {
                                    let path = dir.join(format!("slot-{slot}.json"));
                                    match stamp_of(&path) {
                                        None => Done::Missing(slot),
                                        Some(stamp) if known.get(&slot) == Some(&stamp) => {
                                            Done::Unchanged(slot)
                                        }
                                        Some(stamp) => {
                                            read += 1;
                                            Done::Meta {
                                                slot,
                                                stamp,
                                                light: read_light(&path, slot),
                                            }
                                        }
                                    }
                                };
                                if send.send(message).is_err() {
                                    return;
                                }
                            }
                            let millis = started.elapsed().as_secs_f64() * 1000.;
                            if send.send(Done::Scanned { millis, read }).is_err() {
                                return;
                            }
                        }
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, done })
    }

    pub(super) fn scan(
        &self,
        dir: PathBuf,
        slots: std::ops::RangeInclusive<usize>,
        known: HashMap<usize, Stamp>,
    ) -> bool {
        self.jobs.send(Job::Scan { dir, slots, known }).is_ok()
    }

    pub(super) fn full(&self, slot: usize, path: PathBuf) -> bool {
        self.jobs.send(Job::Full { slot, path }).is_ok()
    }
}
