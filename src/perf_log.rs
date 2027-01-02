//! The Switch's long-session perf log: one line every 30 s appended to
//! `sdmc:/switch/clannad-remake/perf-log.txt`, so a slowdown after an hour of play can be read
//! back as numbers (frame times next to heap, caches and history length) instead of guessed at.
//!
//! Cheap by design: the render thread only adds two numbers per frame; the line is formatted
//! every 30 s and written off the main thread. Every failure is ignored. An empty file
//! `sdmc:/switch/clannad-remake/no-perf-log` turns it off.

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(30);
/// A frame this long or longer counts as a hitch.
const SLOW_MS: f32 = 50.;
/// Past this size the file starts over, so a forgotten log cannot fill the card.
const MAX_FILE_BYTES: u64 = 4 << 20;

unsafe extern "C" {
    fn nxshim_memory(used: *mut u64, total: *mut u64);
    fn nxshim_mallinfo(arena: *mut u64, in_use: *mut u64);
}

struct Window {
    origin: Instant,
    started: Option<Instant>,
    frames: u32,
    interval_sum: f64,
    interval_max: f32,
    work_sum: f64,
    work_max: f32,
    slow: u32,
    /// Lines not yet on the card (the writer was still busy).
    pending: String,
    header_written: bool,
}

static WINDOW_STATE: Mutex<Option<Window>> = Mutex::new(None);
static WRITING: AtomicBool = AtomicBool::new(false);
static SAVE_LAST_MS: AtomicU64 = AtomicU64::new(0);
static SAVE_MAX_MS: AtomicU64 = AtomicU64::new(0);

fn path() -> String {
    format!("{}/perf-log.txt", crate::switch::SD_ROOT)
}

fn enabled() -> bool {
    static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAG.get_or_init(|| {
        !std::path::Path::new(&format!("{}/no-perf-log", crate::switch::SD_ROOT)).exists()
    })
}

/// A save file write took `ms` (autosave, slot save): the main thread stood still that long.
pub fn note_save(ms: u64) {
    SAVE_LAST_MS.store(ms, Ordering::Relaxed);
    SAVE_MAX_MS.fetch_max(ms, Ordering::Relaxed);
}

/// Records one presented frame: `interval_ms` since the previous frame began, `work_ms` spent
/// building and drawing this one. Returns true when a line is due; the caller then gathers its
/// numbers and calls [`line`].
pub fn frame(interval_ms: f32, work_ms: f32) -> bool {
    let Ok(mut guard) = WINDOW_STATE.try_lock() else {
        return false;
    };
    let now = Instant::now();
    let window = guard.get_or_insert_with(|| Window {
        origin: now,
        started: None,
        frames: 0,
        interval_sum: 0.,
        interval_max: 0.,
        work_sum: 0.,
        work_max: 0.,
        slow: 0,
        pending: String::new(),
        header_written: false,
    });
    let started = *window.started.get_or_insert(now);
    window.frames += 1;
    window.interval_sum += f64::from(interval_ms);
    window.interval_max = window.interval_max.max(interval_ms);
    window.work_sum += f64::from(work_ms);
    window.work_max = window.work_max.max(work_ms);
    window.slow += u32::from(interval_ms >= SLOW_MS);
    now.duration_since(started) >= WINDOW
}

/// Numbers only the caller can read (renderer, UI, audio).
#[derive(Default)]
pub struct Fields {
    pub scene: (u64, usize),
    pub hd: (u64, usize),
    pub thumbs: (u64, usize),
    pub slot_textures: usize,
    pub text_buffers: usize,
    pub history: usize,
    pub rollback: usize,
    pub rollback_flags: usize,
    pub music_pcm: u64,
    pub asset_cache: (u64, u64),
    /// (bytes in chunks, bytes handed out) of the small-block allocator.
    pub small_heap: (usize, usize),
    pub view: String,
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1048576.0
}

/// Formats the window's line, resets the window and hands the text to a writer thread.
pub fn line(fields: Fields) {
    let Ok(mut guard) = WINDOW_STATE.try_lock() else {
        return;
    };
    let Some(window) = guard.as_mut() else {
        return;
    };
    let now = Instant::now();
    let span = window
        .started
        .map_or(0., |started| now.duration_since(started).as_secs_f64());
    let frames = window.frames.max(1);
    let (mut used, mut total, mut arena, mut in_use) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: live locals; nxshim only writes them.
    unsafe {
        nxshim_memory(&mut used, &mut total);
        nxshim_mallinfo(&mut arena, &mut in_use);
    }
    if !window.header_written {
        window.header_written = true;
        window.pending.push_str(
            "# --- 启动 --- 每 30 秒一行。t=运行秒数 fps=平均帧率 iv=帧间隔平均/最大ms \
             work=每帧耗时平均/最大ms slow=≥50ms帧数 mem=进程内存MiB malloc=newlib堆(向系统取/在用)MiB \
             small=小块分配器(块/在用)MiB scene/hd/thumb=GPU图缓存MiB/张 slots=普通纹理槽 \
             text=已排版文字 hist=回想条数 rb=回滚快照数/旗标总数 pcm=音乐PCM MiB \
             asset=常驻槽/文件缓存MiB save=最近/最大存档写入ms\n",
        );
    }
    let _ = writeln!(
        window.pending,
        "t={:.0} view={} fps={:.1} iv={:.1}/{:.0} work={:.1}/{:.0} slow={} mem={:.0}/{:.0} \
         malloc={:.0}/{:.0} small={:.0}/{:.0} scene={:.0}/{} hd={:.0}/{} thumb={:.0}/{} slots={} \
         text={} hist={} rb={}/{} pcm={:.0} asset={:.0}/{:.0} save={}/{}",
        now.duration_since(window.origin).as_secs_f64(),
        fields.view,
        f64::from(window.frames) / span.max(0.001),
        window.interval_sum / f64::from(frames),
        window.interval_max,
        window.work_sum / f64::from(frames),
        window.work_max,
        window.slow,
        mib(used),
        mib(total),
        mib(arena),
        mib(in_use),
        mib(fields.small_heap.0 as u64),
        mib(fields.small_heap.1 as u64),
        mib(fields.scene.0),
        fields.scene.1,
        mib(fields.hd.0),
        fields.hd.1,
        mib(fields.thumbs.0),
        fields.thumbs.1,
        fields.slot_textures,
        fields.text_buffers,
        fields.history,
        fields.rollback,
        fields.rollback_flags,
        mib(fields.music_pcm),
        mib(fields.asset_cache.0),
        mib(fields.asset_cache.1),
        SAVE_LAST_MS.load(Ordering::Relaxed),
        SAVE_MAX_MS.swap(0, Ordering::Relaxed),
    );
    window.started = Some(now);
    window.frames = 0;
    window.interval_sum = 0.;
    window.interval_max = 0.;
    window.work_sum = 0.;
    window.work_max = 0.;
    window.slow = 0;
    if !enabled() {
        window.pending.clear();
        return;
    }
    if window.pending.len() > 64 << 10 {
        // The card has refused for a long while; keep only the newest lines.
        let from = window.pending.len() - (32 << 10);
        // Cut just after a newline (always a char boundary); no newline left means drop all.
        let cut = window.pending.as_bytes()[from..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(window.pending.len(), |i| from + i + 1);
        window.pending.drain(..cut);
    }
    if WRITING.swap(true, Ordering::AcqRel) {
        return;
    }
    let text = std::mem::take(&mut window.pending);
    drop(guard);
    let spawned = std::thread::Builder::new()
        .name("perf-log".into())
        .stack_size(64 << 10)
        .spawn(move || {
            let path = path();
            let restart = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_FILE_BYTES);
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(!restart)
                .write(true)
                .truncate(restart)
                .open(&path)
                .and_then(|mut file| file.write_all(text.as_bytes()));
            WRITING.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        WRITING.store(false, Ordering::Release);
    }
}
