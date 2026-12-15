//! Nintendo Switch (Atmosphère homebrew) glue: data folders and save data, the asset banks, the
//! controllers, rumble, the system's button font and applet events. The C side is
//! switch/nxshim/nxshim.c; window and touch come from the patched winit
//! (switch/patches/winit.patch). Controller mapping itself is the portable crate::gamepad.
use crate::gamepad::Raw;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Logs, the optional data folder and (for the .nro) saves live here on the SD card.
pub const SD_ROOT: &str = "sdmc:/switch/clannad-remake";
/// Initial size of the console save data, and its journal. Matches the NACP
/// (switch/scripts/make_nacp.py): a save holds at most `persistence::MAX_SAVE_BYTES` (16 MiB),
/// and every write is committed on its own, so the journal covers the largest single write.
pub const SAVE_SIZE: i64 = 64 << 20;
pub const SAVE_JOURNAL: i64 = 32 << 20;
/// Grow the save data by this much when less than `SAVE_HEADROOM` is left.
const SAVE_GROW: i64 = 64 << 20;
const SAVE_HEADROOM: i64 = 20 << 20;

unsafe extern "C" {
    fn nxshim_pad_init();
    fn nxshim_pad_read(buttons: *mut u64, style: *mut u32, sticks: *mut i32);
    fn nxshim_pad_single(single: bool);
    fn nxshim_rumble(amplitude: f32);
    fn nxshim_is_docked() -> bool;
    fn nxshim_cpu_boost(on: bool) -> bool;
    fn nxshim_full_memory() -> bool;
    fn nxshim_memory(used: *mut u64, total: *mut u64);
    fn nxshim_nintendo_ext_font(data: *mut *const u8, size: *mut usize) -> bool;
    fn nxshim_events_init();
    fn nxshim_take_events() -> u32;
    fn nxshim_set_window_size(width: u32, height: u32) -> bool;
    fn nxshim_save_mount(size: i64, journal: i64, rc: *mut u32) -> i32;
    fn nxshim_save_commit() -> u32;
    fn nxshim_save_free() -> i64;
    fn nxshim_save_extend(grow: i64, journal: i64) -> u32;
    fn nxshim_save_unmount();
    fn nxshim_time_now(out: *mut u64) -> bool;
    fn nxshim_romfs_mounted() -> bool;
    fn nxshim_shared_font(kind: i32, data: *mut *const u8, size: *mut usize) -> bool;
    fn nxshim_fb_open(width: u32, height: u32) -> bool;
    fn nxshim_fb_present(pixels: *const u32, width: u32, height: u32);
    fn nxshim_fb_close();
    fn nxshim_main_loop() -> bool;
    fn nxshim_console_message(ascii: *const std::ffi::c_char);
    fn nxshim_pad_buttons() -> u64;
}

static SAVE_ROOT: OnceLock<PathBuf> = OnceLock::new();
static CONSOLE_SAVE: AtomicBool = AtomicBool::new(false);
static NOTICE: OnceLock<String> = OnceLock::new();

/// Mounts the save data, creates the SD folders and opens the asset banks. Call before the UI
/// is built. Without usable game data (RomFS or the SD card data folder) it shows why on screen,
/// waits for +, and returns an error so the program ends.
/// CPU boost (1785 MHz) for loading; off again before the first frame (it also slows the GPU).
pub fn cpu_boost(on: bool) -> bool {
    // SAFETY: applet service call, no pointers.
    unsafe { nxshim_cpu_boost(on) }
}

/// Running as a full application (not the .nro in applet mode, which has little memory).
pub fn full_memory() -> bool {
    // SAFETY: reads the applet type libnx recorded at start-up.
    unsafe { nxshim_full_memory() }
}

static STARTUP_LOG: std::sync::Mutex<Option<(std::time::Instant, String)>> =
    std::sync::Mutex::new(None);

/// Start-up timing: stderr and `sdmc:/switch/clannad-remake/startup-times.txt`. Marks only
/// append in memory; [`startup_flush`] writes the file and drains stderr at a few checkpoints.
/// Rewriting the file on every mark cost one SD write per stage, and `bundled_file` called a
/// mark while holding the asset cache lock, so the log serialised the very reads it measured.
///
/// The `eprint!` that used to sit here was the same mistake in another form: it ran while
/// holding STARTUP_LOG, and with the story's large reads on the same card it took 2.25 s on a
/// console. That froze the main thread just after the title menu appeared, and the story
/// thread then waited 1.56 s for the log lock. Both are gone now that a mark does no I/O.
pub fn startup_mark(stage: &str) {
    let enter = std::time::Instant::now();
    let mut log = STARTUP_LOG.lock().unwrap_or_else(|e| e.into_inner());
    let lock_us = enter.elapsed().as_micros() as u64;
    let (start, text) = log.get_or_insert_with(|| {
        // The build on the first line: a log from an older install is told apart at a glance.
        let header = format!("版本 {}\n", crate::asset_data::BUILD_COMMIT);
        (std::time::Instant::now(), header)
    });
    let mut line = format!("{:8.3}s  {stage}", start.elapsed().as_secs_f64());
    // The timestamp above is taken after the lock is held, so a wait here is invisible in it.
    // Surface it, otherwise a stalled mark looks like a gap in the programme instead of a gap
    // in the logging.
    if lock_us > 10_000 {
        line.push_str(&format!("  [等锁{:.0}ms]", lock_us as f64 / 1000.0));
    }
    line.push('\n');
    text.push_str(&line);
}

/// The log file's write order: a background write must never overwrite newer timings.
static LOG_SEQ: AtomicU64 = AtomicU64::new(0);
static LOG_WRITTEN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

/// Bytes of the log already sent to stderr. The text only grows and is appended a whole line
/// at a time, so this always sits on a line boundary and slicing there is valid UTF-8.
static LOG_PRINTED: AtomicUsize = AtomicUsize::new(0);

fn log_snapshot() -> Option<(String, u64)> {
    let log = STARTUP_LOG.lock().unwrap_or_else(|e| e.into_inner());
    let (_, text) = log.as_ref()?;
    Some((text.clone(), LOG_SEQ.fetch_add(1, Ordering::SeqCst) + 1))
}

fn write_log(text: String, seq: u64) {
    let mut written = LOG_WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    if seq <= *written {
        return;
    }
    // Drain stderr here, on the writer thread, and only the part not sent yet. Blocking on a
    // busy card is harmless here; it used to freeze the main thread (see startup_mark).
    let printed = LOG_PRINTED.load(Ordering::Relaxed);
    if text.len() > printed {
        let mut out = String::new();
        for line in text[printed..].lines() {
            out.push_str("[startup] ");
            out.push_str(line);
            out.push('\n');
        }
        eprint!("{out}");
        LOG_PRINTED.store(text.len(), Ordering::Relaxed);
    }
    let _ = std::fs::write(format!("{SD_ROOT}/startup-times.txt"), text.as_bytes());
    *written = seq;
}

/// Writes the buffered start-up timings to the SD card, off the main thread. Called at
/// checkpoints (interface up, first frame, story installed, title menu live). Writing it on
/// the main thread was starved by the story's large reads — 1.6 s on a console — which held
/// up the window hand-over and everything after it.
pub fn startup_flush() {
    let Some((text, seq)) = log_snapshot() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("startup-log".into())
        .stack_size(128 << 10)
        .spawn({
            let text = text.clone();
            move || write_log(text, seq)
        });
    if spawned.is_err() {
        // No thread available: write it here rather than lose the timings.
        write_log(text, seq);
    }
}

/// Same, on the calling thread: the quit and fatal paths end the process right after, so a
/// background write might never run.
pub fn startup_flush_sync() {
    if let Some((text, seq)) = log_snapshot() {
        write_log(text, seq);
    }
}

pub fn init() -> anyhow::Result<()> {
    // SAFETY: applet hook registration on the main thread, before the event loop.
    unsafe { nxshim_events_init() };
    let _ = std::fs::create_dir_all(SD_ROOT);
    let sd_saves = PathBuf::from(format!("{SD_ROOT}/saves"));
    let mut notices = Vec::new();
    let mut rc = 0;
    // SAFETY: account / save-data services, main thread, before anything reads saves.
    let mounted = unsafe { nxshim_save_mount(SAVE_SIZE, SAVE_JOURNAL, &mut rc) };
    let root = if mounted == 1 {
        CONSOLE_SAVE.store(true, Ordering::SeqCst);
        let root = PathBuf::from("save:/");
        import_sd_saves(&sd_saves, &root);
        root
    } else {
        if mounted < 0 {
            let message = format!("无法打开主机存档（0x{rc:x}），本次使用 SD 卡存档");
            eprintln!("{message}");
            notices.push(message);
        }
        let _ = std::fs::create_dir_all(&sd_saves);
        sd_saves
    };
    let _ = SAVE_ROOT.set(root);
    match crate::asset_data::mount() {
        Ok(None) => {}
        Ok(Some(warning)) => {
            // The index fits this program: continue, and say so in game and in fatal.txt.
            eprintln!("{warning}");
            write_fatal(&format!("警告（游戏继续运行）：\n{warning}\n"));
            notices.push(format!(
                "数据版本与程序不一致，继续运行（详见 {SD_ROOT}/fatal.txt）"
            ));
        }
        Err(message) => {
            // SAFETY: reads a flag set in userAppInit.
            let romfs = unsafe { nxshim_romfs_mounted() };
            let detail = format!(
                "{message}\n\nRomFS：{}",
                if romfs {
                    "已挂载（完整 NSP）"
                } else {
                    "无（精简 NSP 或 .nro，从 SD 卡读取）"
                }
            );
            eprintln!("{detail}");
            write_fatal(&detail);
            show_fatal_message("无法启动 CLANNAD", &detail);
            close_saves();
            anyhow::bail!("game data unavailable: {message}");
        }
    }
    // Original-game audio is external (upstream model): either converted
    // files in data/audio/ or the Steam originals in data/original/. Missing
    // audio used to surface as a silent exit at the title menu; say what is
    // missing and where it goes, on screen, instead.
    if !audio_present() {
        let detail = format!(
            "缺少原版音频文件，游戏暂时无法启动。\n\n\
             请把 Steam 版 CLANNAD 安装目录里的 bgm、koe、Wav 三个文件夹\n\
             复制到 SD 卡：\n{SD_ROOT}/data/original/\n\
             （即 data/original/bgm/*.nwa、data/original/koe/*.ovk、\n\
             data/original/Wav/*.nwa）\n\n\
             或者把转换后的音频（BGM30.ogg、voice-*.ogg、effect-*.wav）\n\
             放到：\n{SD_ROOT}/data/audio/"
        );
        eprintln!("{detail}");
        write_fatal(&detail);
        show_fatal_message("缺少原版音频文件", &detail);
        close_saves();
        anyhow::bail!("original audio missing");
    }
    if !notices.is_empty() {
        let _ = NOTICE.set(notices.join("\n"));
    }
    startup_mark("存档与数据已挂载");
    // The timings are buffered in memory: put a fresh file on the card now, so a start that
    // never reaches the first checkpoint cannot leave the previous launch's timings behind.
    startup_flush();
    Ok(())
}

/// Quit tracing: `sdmc:/switch/clannad-remake/exit-log.txt`, rewritten by the first mark of
/// each quit, so a quit that hangs shows the last stage it reached.
pub fn exit_mark(stage: &str) {
    static LOG: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    // The start-up timings are buffered in memory: keep them before the process ends.
    startup_flush_sync();
    let mut text = LOG.lock().unwrap_or_else(|e| e.into_inner());
    text.push_str(stage);
    text.push('\n');
    eprintln!("[exit] {stage}");
    let _ = std::fs::write(format!("{SD_ROOT}/exit-log.txt"), text.as_bytes());
}

/// Is any original audio on the card: converted `data/audio/BGM30.ogg`, or
/// Steam originals under `data/original/` (a `.nwa`/`.ovk` within two levels)?
fn audio_present() -> bool {
    let sd = crate::asset_data::SD_DATA;
    if Path::new(&format!("{sd}audio/BGM30.ogg")).is_file() {
        return true;
    }
    if let Some(root) = crate::asset_data::data_root() {
        if root.join("audio/BGM30.ogg").is_file() {
            return true;
        }
    }
    fn has_original(dir: &Path, depth: u32) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                depth > 0 && has_original(&path, depth - 1)
            } else {
                path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("nwa") || ext.eq_ignore_ascii_case("ovk")
                })
            }
        })
    }
    has_original(Path::new(&format!("{sd}original")), 2)
}

fn write_fatal(text: &str) {
    startup_flush_sync();
    let _ = std::fs::write(format!("{SD_ROOT}/fatal.txt"), format!("{text}\n"));
}

/// The system's shared font of one kind (PlSharedFontType: 0 Standard, 1 Simplified Chinese).
fn shared_font(kind: i32) -> Option<&'static [u8]> {
    let mut data = std::ptr::null();
    let mut size = 0;
    // SAFETY: shared fonts stay mapped for the life of the process.
    unsafe {
        (nxshim_shared_font(kind, &mut data, &mut size) && !data.is_null())
            .then(|| std::slice::from_raw_parts(data, size))
    }
}

/// A full-screen message drawn before winit / EGL own the window (nothing of the game's own
/// data is needed: the text uses the system's Chinese font). Returns once + is pressed or the
/// system asks the program to close.
pub fn show_fatal_message(title: &str, body: &str) {
    use glyphon::{
        Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap, fontdb,
    };
    const W: u32 = 1280;
    const H: u32 = 720;
    const LEFT: i32 = 80;
    const PLUS: u64 = 1 << 10; // HidNpadButton_Plus
    let fonts: Vec<&'static [u8]> = [1, 0].into_iter().filter_map(shared_font).collect();
    // SAFETY: the window is still free: winit and EGL start after this.
    if fonts.is_empty() || !unsafe { nxshim_fb_open(W, H) } {
        let text = std::ffi::CString::new(format!(
            "CLANNAD: the game data is missing or does not match this program.\n\
             Copy the data folder to {}\nDetails: {SD_ROOT}/fatal.txt",
            crate::asset_data::SD_DATA
        ))
        .unwrap_or_default();
        // SAFETY: NUL-terminated ASCII; the console owns the window until it returns.
        unsafe { nxshim_console_message(text.as_ptr()) };
        return;
    }
    let mut db = fontdb::Database::new();
    for bytes in &fonts {
        db.load_font_source(fontdb::Source::Binary(std::sync::Arc::new(*bytes)));
    }
    let family = db
        .faces()
        .next()
        .map(|face| face.families[0].0.clone())
        .unwrap_or_default();
    let mut font_system = FontSystem::new_with_locale_and_db("zh-CN".into(), db);
    let mut cache = SwashCache::new();
    // RGBA8 in memory (R first), so 0xAABBGGRR as a little-endian u32.
    let mut pixels = vec![0xff18_1010u32; (W * H) as usize];
    let mut draw = |pixels: &mut [u32], text: &str, size: f32, top: i32, color: Color| -> i32 {
        let mut buffer = Buffer::new(&mut font_system, Metrics::new(size, size * 1.45));
        buffer.set_size(Some((W as i32 - 2 * LEFT) as f32), None);
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_text(
            text,
            &Attrs::new().family(Family::Name(&family)),
            Shaping::Advanced,
            None,
        );
        buffer.draw(&mut font_system, &mut cache, color, |x, y, w, h, c| {
            let alpha = u32::from(c.a());
            if alpha == 0 {
                return;
            }
            for py in (top + y)..(top + y + h as i32) {
                for px in (LEFT + x)..(LEFT + x + w as i32) {
                    if px < 0 || py < 0 || px >= W as i32 || py >= H as i32 {
                        continue;
                    }
                    let pixel = &mut pixels[(py as u32 * W + px as u32) as usize];
                    let mix =
                        |dst: u32, src: u8| (u32::from(src) * alpha + dst * (255 - alpha)) / 255;
                    let (r, g, b) = (*pixel & 0xff, (*pixel >> 8) & 0xff, (*pixel >> 16) & 0xff);
                    *pixel = 0xff00_0000 | mix(b, c.b()) << 16 | mix(g, c.g()) << 8 | mix(r, c.r());
                }
            }
        });
        let height = buffer
            .layout_runs()
            .map(|run| run.line_top + run.line_height)
            .fold(0f32, f32::max);
        top + height.ceil() as i32
    };
    let mut top = draw(
        &mut pixels[..],
        title,
        40.,
        60,
        Color::rgb(0xff, 0xd8, 0x80),
    );
    top = draw(
        &mut pixels[..],
        body,
        22.,
        top + 24,
        Color::rgb(0xee, 0xee, 0xee),
    );
    let footer = format!("按 + 键退出。此信息也写在 {SD_ROOT}/fatal.txt");
    draw(
        &mut pixels[..],
        &footer,
        22.,
        (top + 32).max(H as i32 - 90),
        Color::rgb(0x9a, 0xc8, 0xff),
    );
    // SAFETY: libnx pad / applet / framebuffer calls on the main thread.
    unsafe {
        nxshim_pad_init();
        // + held since launch does not count: wait for a fresh press.
        let mut previous = u64::MAX;
        while nxshim_main_loop() {
            nxshim_fb_present(pixels.as_ptr(), W, H);
            let buttons = nxshim_pad_buttons();
            if buttons & PLUS != 0 && previous & PLUS == 0 {
                break;
            }
            previous = buttons;
            std::thread::sleep(Duration::from_millis(16));
        }
        nxshim_fb_close();
    }
}

static SPLASH_OPEN: AtomicBool = AtomicBool::new(false);

/// Opens the linear framebuffer and presents a plain black frame, so the window can be handed back
/// to winit/EGL before the renderer is built.
///
/// No picture is drawn: the white wordmark was removed on request. The open/present/close sequence
/// itself is kept, because that hand-over is what libnx needs -- keeping the framebuffer open while
/// the renderer was built crashed on hardware (the removed `late-splash-close` switch), and dropping
/// the sequence entirely coincided with the title intro no longer being seen. Presenting black keeps
/// the display path byte-for-byte the one the title was verified against, without the white flash.
///
/// False when the framebuffer could not be opened; start-up then proceeds exactly as before.
pub fn splash_blank() -> bool {
    const W: u32 = 1280;
    const H: u32 = 720;
    // SAFETY: the window is still free: winit and EGL start after this.
    if !unsafe { nxshim_fb_open(W, H) } {
        return false;
    }
    // RGBA8 in memory (R first), so 0xAABBGGRR as a little-endian u32: opaque black.
    let pixels = vec![0xff00_0000u32; (W * H) as usize];
    // SAFETY: W*H RGBA8 pixels; the framebuffer is open on the main thread.
    unsafe { nxshim_fb_present(pixels.as_ptr(), W, H) };
    SPLASH_OPEN.store(true, Ordering::SeqCst);
    true
}

/// Hands the window back before winit creates it: the linear framebuffer and EGL cannot both own
/// it. Idempotent, so a later resume does nothing.
pub fn splash_close() {
    if SPLASH_OPEN.swap(false, Ordering::SeqCst) {
        // SAFETY: opened by splash_blank() on the main thread, closed before the window is created.
        unsafe { nxshim_fb_close() };
    }
}

/// Play-time memory watermark: `sdmc:/switch/clannad-remake/memory.txt`.
///
/// Rewritten when the process used-byte high-water mark grows by 8 MiB or more, and about every
/// 15 s otherwise. The write and its stderr line run off the main thread: a mark that printed
/// while the card was busy is what used to freeze the title.
///
/// `cache` is called only on the way to an actual write: it takes both asset locks, and doing
/// that every frame contended with the story thread's reads.
pub fn memory_tick(music_pcm: u64, cache: impl FnOnce() -> (u64, u64)) {
    static PEAK: AtomicU64 = AtomicU64::new(0);
    static LAST_MS: AtomicU64 = AtomicU64::new(0);
    static SAMPLED_MS: AtomicU64 = AtomicU64::new(0);
    static WRITING: AtomicBool = AtomicBool::new(false);
    // Own clock: taking STARTUP_LOG every frame would contend with the story thread's marks.
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let now_ms = ORIGIN.get_or_init(Instant::now).elapsed().as_millis() as u64;
    // Leave the card to start-up. The menu is up by ~3 s; the first line is after that.
    if now_ms < 8_000 {
        return;
    }
    // Sample at 4 Hz rather than per frame: two svcGetInfo calls 60 times a second bought
    // nothing, and the growth test only needs to notice a step within a quarter second.
    let sampled = SAMPLED_MS.load(Ordering::Relaxed);
    if sampled != 0 && now_ms.saturating_sub(sampled) < 250 {
        return;
    }
    SAMPLED_MS.store(now_ms, Ordering::Relaxed);
    let mut used = 0u64;
    let mut total = 0u64;
    // SAFETY: both pointers are live locals; nxshim only writes them.
    unsafe { nxshim_memory(&mut used, &mut total) };
    let previous = PEAK.fetch_max(used, Ordering::SeqCst);
    let peak = previous.max(used);
    let grew = used > previous.saturating_add(8 << 20);
    let last = LAST_MS.load(Ordering::Relaxed);
    let due = last == 0 || now_ms.saturating_sub(last) >= 15_000;
    if !grew && !due {
        return;
    }
    if WRITING.swap(true, Ordering::AcqRel) {
        return;
    }
    let (resident_slots, file_cache) = cache();
    let text = format!(
        "峰值 {peak_mib:.1} MiB（启动后 {secs:.0} s）\n\
         当前 {used_mib:.1} / {total_mib:.1} MiB\n\
         常驻槽 {slots:.1} MiB\n\
         文件缓存 {files:.1} MiB\n\
         音乐 PCM {music:.1} MiB\n\
         \n\
         常驻槽应保持平稳：语音和背景音乐不再永久留在里面。\n\
         音乐 PCM 是当前一首（16-bit），切歌后换成下一首，停止后应为 0。\n",
        peak_mib = peak as f64 / 1048576.0,
        secs = now_ms as f64 / 1000.0,
        used_mib = used as f64 / 1048576.0,
        total_mib = total as f64 / 1048576.0,
        slots = resident_slots as f64 / 1048576.0,
        files = file_cache as f64 / 1048576.0,
        music = music_pcm as f64 / 1048576.0,
    );
    let spawned = std::thread::Builder::new()
        .name("memory-log".into())
        .stack_size(128 << 10)
        .spawn(move || {
            eprintln!("[memory]\n{text}");
            let _ = std::fs::write(format!("{SD_ROOT}/memory.txt"), text.as_bytes());
            WRITING.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        WRITING.store(false, Ordering::Release);
    } else {
        // Only count a line that was actually handed off, so a failed spawn retries sooner.
        LAST_MS.store(now_ms, Ordering::Relaxed);
    }
}

/// Where saves, settings and records go: the console's save data (installed NSP) or the SD
/// card (.nro, or when the save data could not be opened).
pub fn save_root() -> PathBuf {
    SAVE_ROOT
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(format!("{SD_ROOT}/saves")))
}

/// Console wall clock in Unix seconds, or None when the time service is not up.
///
/// Saves record this instead of trusting the file's mtime: the account-save
/// filesystem reports no timestamps, so `modified()` is 1970 there while the SD
/// path used by the .nro does report them.
pub fn wall_clock_secs() -> Option<u64> {
    let mut now = 0u64;
    // SAFETY: `now` is a live local that outlives the call, and nxshim only writes
    // it after the time service reported success.
    if unsafe { nxshim_time_now(&mut now) } {
        Some(now)
    } else {
        None
    }
}

/// True when saves are in the console's save data (Data Management, JKSV, Checkpoint).
pub fn console_save() -> bool {
    CONSOLE_SAVE.load(Ordering::SeqCst)
}

/// A message for the player from start-up, if any.
pub fn startup_notice() -> Option<&'static str> {
    NOTICE.get().map(String::as_str)
}

/// Makes everything written to the save data permanent. Nothing written to "save:" survives a
/// crash or power loss until this runs, so every save writer calls it. Grows the save data
/// when it is nearly full.
pub fn commit_saves() {
    if !console_save() {
        return;
    }
    // SAFETY: plain fs calls on the mounted device.
    unsafe {
        let rc = nxshim_save_commit();
        if rc != 0 {
            eprintln!("save commit failed: 0x{rc:x}");
        }
        let free = nxshim_save_free();
        if (0..SAVE_HEADROOM).contains(&free) {
            let rc = nxshim_save_extend(SAVE_GROW, SAVE_JOURNAL);
            if rc != 0 {
                eprintln!("save data could not grow: 0x{rc:x}");
            }
        }
    }
}

/// Commits and unmounts the save data; call on exit.
pub fn close_saves() {
    if console_save() {
        // SAFETY: the game has finished writing.
        unsafe { nxshim_save_unmount() };
    }
}

/// The first launch as an installed title takes over the .nro's saves from the SD card.
fn import_sd_saves(from: &Path, to: &Path) {
    let empty = std::fs::read_dir(to).map_or(true, |mut d| d.next().is_none());
    if !empty || !from.is_dir() {
        return;
    }
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                std::fs::create_dir_all(&dest)?;
                copy(&entry.path(), &dest)?;
            } else {
                std::fs::copy(entry.path(), &dest)?;
                // Commit per file so a large import never overruns the journal.
                // SAFETY: plain fs call on the mounted device.
                unsafe { nxshim_save_commit() };
            }
        }
        Ok(())
    }
    if let Err(error) = copy(from, to) {
        eprintln!("importing SD saves failed: {error}");
    }
    commit_saves();
}

pub fn docked() -> bool {
    // SAFETY: a plain applet query.
    unsafe { nxshim_is_docked() }
}

/// Sets the framebuffer size; only before the EGL surface is created.
pub fn set_window_size(width: u32, height: u32) -> bool {
    // SAFETY: plain libnx window call.
    unsafe { nxshim_set_window_size(width, height) }
}

/// The NintendoExt shared font (button symbols), mapped by the system.
pub fn nintendo_ext_font() -> Option<&'static [u8]> {
    let mut data = std::ptr::null();
    let mut size = 0;
    // SAFETY: the shared font stays mapped for the life of the process.
    unsafe {
        (nxshim_nintendo_ext_font(&mut data, &mut size) && !data.is_null())
            .then(|| std::slice::from_raw_parts(data, size))
    }
}

/// Applet events since the last call.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemEvents {
    pub focus_lost: bool,
    pub focus_gained: bool,
    /// Back from sleep.
    pub resumed: bool,
    /// Docked / handheld changed.
    pub mode_changed: bool,
    pub exit_requested: bool,
}

pub fn take_events() -> SystemEvents {
    // SAFETY: atomic read-and-clear in C.
    let bits = unsafe { nxshim_take_events() };
    SystemEvents {
        focus_lost: bits & 1 != 0,
        focus_gained: bits & 2 != 0,
        resumed: bits & 4 != 0,
        mode_changed: bits & 8 != 0,
        exit_requested: bits & 16 != 0,
    }
}

/// Player 1's controller (handheld, detached pair, Pro Controller or one sideways Joy-Con).
pub struct Pad {
    single: bool,
    rumble_until: Option<Instant>,
}

impl Pad {
    pub fn new() -> Self {
        // SAFETY: libnx hid/pad setup (hid is reference counted, winit also opens it).
        unsafe { nxshim_pad_init() };
        Self {
            single: false,
            rumble_until: None,
        }
    }

    /// Reads the pad once; call once per frame.
    pub fn read(&mut self) -> Raw {
        let (mut buttons, mut style, mut sticks) = (0u64, 0u32, [0i32; 4]);
        // SAFETY: out-pointers to locals; four sticks values.
        unsafe { nxshim_pad_read(&mut buttons, &mut style, sticks.as_mut_ptr()) };
        if let Some(until) = self.rumble_until
            && Instant::now() >= until
        {
            self.rumble_until = None;
            // SAFETY: stops the vibration.
            unsafe { nxshim_rumble(0.) };
        }
        Raw::from_hid(
            buttons,
            style,
            (sticks[0], sticks[1]),
            (sticks[2], sticks[3]),
        )
    }

    /// A lone Joy-Con counts as a whole controller (the single Joy-Con preset).
    pub fn set_single_joycon(&mut self, single: bool) {
        if single != self.single {
            self.single = single;
            // SAFETY: hid assignment mode for player 1.
            unsafe { nxshim_pad_single(single) };
        }
    }

    /// A short HD Rumble pulse.
    pub fn pulse(&mut self, amplitude: f32, length: Duration) {
        // SAFETY: vibration values for the connected controllers.
        unsafe { nxshim_rumble(amplitude) };
        self.rumble_until = Some(Instant::now() + length);
    }
}

impl Default for Pad {
    fn default() -> Self {
        Self::new()
    }
}
