//! Save-page timing probes: `sdmc:/switch/clannad-remake/archive-times.txt` on the Switch,
//! nothing elsewhere.
//!
//! Every visit to the save/load page (and every load from it) starts a section measured from
//! the press: input, page state, the background save scan, each card, each thumbnail request /
//! decode / upload, the first frame that carried the page, all thumbnails ready, and the load's
//! own steps (full art, music, snapshot). The first line names the build, like
//! `startup-times.txt`, so a log from an older install is told apart at a glance.
//!
//! A mark only appends to memory. The file is rewritten off the calling thread at a few
//! checkpoints (and at most about once a second while marks keep coming), so the probes never
//! put an SD write on the render thread they are measuring.

#[cfg(target_os = "horizon")]
mod imp {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    /// Marks after this long belong to play, not to opening the page; they are dropped.
    const WINDOW: Duration = Duration::from_secs(30);
    /// Keep the file small: older sections are dropped once the text passes this.
    const CAP: usize = 192 * 1024;

    struct Probe {
        origin: Option<Instant>,
        text: String,
        session: u32,
        last_flush: Option<Instant>,
        /// One "first frame" and one "all thumbnails ready" line per section.
        frame_marked: bool,
        thumbs_marked: bool,
        thumbs_seen: bool,
        /// Byte offset of the first section, so trimming keeps the header.
        body_start: usize,
    }

    static PROBE: Mutex<Probe> = Mutex::new(Probe {
        origin: None,
        text: String::new(),
        session: 0,
        last_flush: None,
        frame_marked: false,
        thumbs_marked: false,
        thumbs_seen: false,
        body_start: 0,
    });
    static PROCESS: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    static SEQ: AtomicU64 = AtomicU64::new(0);
    static WRITTEN: Mutex<u64> = Mutex::new(0);

    fn lock() -> std::sync::MutexGuard<'static, Probe> {
        PROBE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn thread_name() -> String {
        std::thread::current()
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| "?".into())
    }

    pub fn begin(label: &str) {
        let process = *PROCESS.get_or_init(Instant::now);
        let mut probe = lock();
        if probe.text.is_empty() {
            probe.text = format!(
                "版本 {}\n存档页计时：每段从按键算起（毫秒），[ ] 内是记录它的线程。\n",
                crate::asset_data::BUILD_COMMIT
            );
            probe.body_start = probe.text.len();
        }
        if probe.text.len() > CAP {
            // Drop the oldest sections, keep the header.
            let cut = probe.text.len() - CAP / 2;
            let from = probe.text[cut..]
                .find("\n=== ")
                .map_or(probe.text.len(), |i| cut + i + 1);
            let start = probe.body_start;
            probe.text.replace_range(start..from, "（更早的记录已删去）\n");
        }
        probe.session += 1;
        let line = format!(
            "\n=== 第 {} 次  {label}  （程序启动后 {:.3}s）===\n",
            probe.session,
            process.elapsed().as_secs_f64()
        );
        probe.text.push_str(&line);
        probe.origin = Some(Instant::now());
        probe.frame_marked = false;
        probe.thumbs_marked = false;
        probe.thumbs_seen = false;
    }

    pub fn active() -> bool {
        lock().origin.is_some_and(|origin| origin.elapsed() < WINDOW)
    }

    fn push(probe: &mut Probe, stage: &str) -> bool {
        let Some(origin) = probe.origin.filter(|o| o.elapsed() < WINDOW) else {
            return false;
        };
        let line = format!(
            "{:9.1}ms  {stage}  [{}]\n",
            origin.elapsed().as_secs_f64() * 1000.,
            thread_name()
        );
        probe.text.push_str(&line);
        true
    }

    pub fn mark(stage: &str) {
        let due = {
            let mut probe = lock();
            push(&mut probe, stage)
                && probe
                    .last_flush
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        };
        if due {
            flush();
        }
    }

    /// The first frame of this section that carried the page (or the zoom). Once per section.
    pub fn frame(stage: &str) {
        let marked = {
            let mut probe = lock();
            if probe.frame_marked {
                return;
            }
            let pushed = push(&mut probe, stage);
            probe.frame_marked |= pushed;
            pushed
        };
        if marked {
            flush();
        }
    }

    /// Thumbnail progress of one frame: the first frame with none outstanding is "all ready".
    pub fn thumbnails(pending: usize, total: usize) {
        let marked = {
            let mut probe = lock();
            if probe.thumbs_marked || probe.origin.is_none_or(|o| o.elapsed() >= WINDOW) {
                return;
            }
            if total > 0 {
                probe.thumbs_seen = true;
            }
            if !probe.thumbs_seen || pending > 0 {
                return;
            }
            let pushed = push(&mut probe, &format!("全部缩略图就绪（本帧 {total} 张）"));
            probe.thumbs_marked |= pushed;
            pushed
        };
        if marked {
            flush();
        }
    }

    pub fn flush() {
        let (text, seq) = {
            let mut probe = lock();
            if probe.text.is_empty() {
                return;
            }
            probe.last_flush = Some(Instant::now());
            (probe.text.clone(), SEQ.fetch_add(1, Ordering::SeqCst) + 1)
        };
        let write = move || {
            let mut written = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
            if seq <= *written {
                return;
            }
            let _ = std::fs::write(
                format!("{}/archive-times.txt", crate::switch::SD_ROOT),
                text.as_bytes(),
            );
            *written = seq;
        };
        let _ = std::thread::Builder::new()
            .name("archive-log".into())
            .stack_size(128 << 10)
            .spawn(write);
    }
}

/// Starts a new section; later marks are measured from this moment.
#[inline]
pub fn begin(_label: &str) {
    #[cfg(target_os = "horizon")]
    imp::begin(_label);
}

/// True within 30 s of the last `begin` (always false off the Switch). Check it before
/// formatting a mark so nothing is built when nobody is listening.
#[inline]
pub fn active() -> bool {
    #[cfg(target_os = "horizon")]
    return imp::active();
    #[cfg(not(target_os = "horizon"))]
    return false;
}

#[inline]
pub fn mark(_stage: &str) {
    #[cfg(target_os = "horizon")]
    imp::mark(_stage);
}

#[inline]
pub fn frame(_stage: &str) {
    #[cfg(target_os = "horizon")]
    imp::frame(_stage);
}

#[inline]
pub fn thumbnails(_pending: usize, _total: usize) {
    #[cfg(target_os = "horizon")]
    imp::thumbnails(_pending, _total);
}

#[inline]
pub fn flush() {
    #[cfg(target_os = "horizon")]
    imp::flush();
}
