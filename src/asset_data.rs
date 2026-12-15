//! Where standard assets live.
//!
//! Desktop builds keep them inside the executable (build.rs), so an asset is a plain
//! `&'static [u8]`. The Nintendo Switch build (`target_os = "horizon"`) embeds nothing large:
//! build.rs turns every asset into a slot in banks written by `switch/scripts/pack_assets.py`,
//! read on demand from the NSP's RomFS (`romfs:/`) or from the SD card
//! (`sdmc:/switch/clannad-remake/data/`). A few files the program reads whole at start-up
//! (fonts, the opening's artwork, large JSON) sit next to the banks under `text/`, named by
//! their repository path, so the program itself stays small.
//!
//! The approach follows the android_platform branch's packed APK banks; the Switch has no
//! file mmap, so slots are read with ordinary file I/O instead.

/// Large JSON documents: embedded on desktop, read at run time on the Switch (`text/<path>`).
#[macro_export]
macro_rules! bundled_text {
    ($path:literal) => {{
        #[cfg(target_os = "horizon")]
        {
            $crate::asset_data::read_text($path)
        }
        #[cfg(not(target_os = "horizon"))]
        {
            Ok::<std::borrow::Cow<'static, str>, anyhow::Error>(std::borrow::Cow::Borrowed(
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path)),
            ))
        }
    }};
}

/// A file's bytes for the rest of the process: embedded on desktop, read once from the data
/// folder (`text/<path>`) on the Switch. build.rs collects these paths for the data folder.
#[macro_export]
macro_rules! bundled_bytes {
    ($path:literal) => {{
        #[cfg(target_os = "horizon")]
        {
            $crate::asset_data::bundled_file($path)
        }
        #[cfg(not(target_os = "horizon"))]
        {
            let bytes: &'static [u8] =
                include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $path));
            bytes
        }
    }};
}

/// [`bundled_bytes!`] as an [`AssetData`] (texture tables). The Switch keeps only the path and
/// reads the file the first time a frame actually uses that texture: start-up used to read all
/// of the opening's artwork up front, although only the title's few pictures are drawn first.
#[macro_export]
macro_rules! bundled_asset {
    ($path:literal) => {{
        #[cfg(target_os = "horizon")]
        {
            $crate::asset_data::file($path)
        }
        #[cfg(not(target_os = "horizon"))]
        {
            $crate::asset_data::embedded($crate::bundled_bytes!($path))
        }
    }};
}

#[cfg(not(target_os = "horizon"))]
pub type AssetData = &'static [u8];

#[cfg(not(target_os = "horizon"))]
pub const fn embedded(bytes: &'static [u8]) -> AssetData {
    bytes
}

/// The asset's bytes for the rest of the process.
#[cfg(not(target_os = "horizon"))]
pub fn resolve(data: AssetData) -> &'static [u8] {
    data
}

/// The asset's bytes for one use (decoding a texture); on the Switch the buffer is freed
/// afterwards instead of staying resident.
#[cfg(not(target_os = "horizon"))]
pub fn load(data: AssetData) -> std::borrow::Cow<'static, [u8]> {
    std::borrow::Cow::Borrowed(data)
}

#[cfg(target_os = "horizon")]
pub use horizon::*;

#[cfg(target_os = "horizon")]
mod horizon {
    use anyhow::{Context, Result, ensure};
    use std::{
        borrow::Cow,
        collections::HashMap,
        fs::File,
        io::{Read, Seek, SeekFrom},
        path::{Path, PathBuf},
        sync::{Mutex, OnceLock},
    };

    #[derive(Clone, Copy, Debug)]
    pub enum AssetData {
        Packed(usize),
        Embedded(&'static [u8]),
        /// A `text/` file read on first use (artwork): nothing is read until a frame needs it.
        File(&'static str),
    }

    pub const fn embedded(bytes: &'static [u8]) -> AssetData {
        AssetData::Embedded(bytes)
    }

    /// Artwork kept as a path until a frame draws it; see [`bundled_file`].
    pub const fn file(path: &'static str) -> AssetData {
        AssetData::File(path)
    }

    /// Slots build.rs assigned; the index file must describe exactly this many.
    pub const COUNT: usize = include!(concat!(env!("OUT_DIR"), "/horizon-count.rs"));
    /// Files read whole from `text/` (every `bundled_text!` / `bundled_bytes!` path).
    pub const FILES: &[&str] = &include!(concat!(env!("OUT_DIR"), "/horizon-files.rs"));
    /// FNV-1a 64 of the slot list (assets.txt) this program was built with. pack_assets.py
    /// writes the same number as `list=` into the data folder's ASSETS_VERSION.
    pub const LIST_FINGERPRINT: u64 = include!(concat!(env!("OUT_DIR"), "/horizon-fingerprint.rs"));
    /// The commit this program was built from (switch/scripts/build.sh), for messages.
    pub const BUILD_COMMIT: &str = match option_env!("CLANNAD_BUILD_COMMIT") {
        Some(commit) => commit,
        None => "unknown",
    };

    /// The SD card data folder (the slim NSP and the .nro read the game data from here).
    pub const SD_DATA: &str = "sdmc:/switch/clannad-remake/data/";
    /// Where the data is looked for, in order: the NSP's RomFS (full NSP), then the SD card.
    const ROOTS: [&str; 2] = ["romfs:/", SD_DATA];

    struct Pack {
        root: PathBuf,
        banks: Vec<Mutex<File>>,
        ranges: Vec<(u32, u32, u32)>,
        /// Slots handed out as `&'static` (audio, menu tints). Read once, kept.
        resident: Mutex<HashMap<usize, &'static [u8]>>,
    }

    static PACK: OnceLock<Pack> = OnceLock::new();
    static FILE_CACHE: Mutex<Option<HashMap<&'static str, &'static [u8]>>> = Mutex::new(None);
    /// Paths being read right now. Two threads asking for the same uncached file used to both
    /// read it (16 MB of NotoSansSC-Bold twice, 0.26 s of extra card traffic at start-up).
    static FILE_LOADING: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

    /// The data folder in use (`romfs:/` or the SD card folder), once mounted.
    pub fn data_root() -> Option<&'static Path> {
        PACK.get().map(|p| p.root.as_path())
    }

    /// What this program needs, for messages.
    pub fn expected_version() -> String {
        format!("程序 {BUILD_COMMIT}，{COUNT} 个资源，清单 {LIST_FINGERPRINT:016x}")
    }

    /// Opens `standard.idx` and its banks. Call once before the UI starts.
    ///
    /// `Ok(None)`: ready. `Ok(Some(warning))`: ready, but the data folder's ASSETS_VERSION is
    /// missing or names another version while the index still fits this program (the player
    /// may continue). `Err(message)`: no usable data folder; the game cannot start.
    pub fn mount() -> std::result::Result<Option<String>, String> {
        if PACK.get().is_some() {
            return Ok(None);
        }
        let mut problems = Vec::new();
        for root in ROOTS {
            let root = Path::new(root);
            if !root.join("standard.idx").is_file() {
                continue;
            }
            let pack = match open(root) {
                Ok(pack) => pack,
                Err(error) => {
                    problems.push(format!(
                        "{}：{error:#}{}",
                        root.display(),
                        found_version(root)
                    ));
                    continue;
                }
            };
            let missing: Vec<&str> = FILES
                .iter()
                .copied()
                .filter(|file| !root.join("text").join(file).is_file())
                .collect();
            if !missing.is_empty() {
                problems.push(format!(
                    "{}：缺少 {} 个文件（例如 text/{}）{}",
                    root.display(),
                    missing.len(),
                    missing[0],
                    found_version(root)
                ));
                continue;
            }
            let warning = check_version(root);
            let _ = PACK.set(pack);
            return Ok(warning);
        }
        Err(if problems.is_empty() {
            format!(
                "找不到游戏数据。\n\n请把 data 文件夹复制到 SD 卡：\n{SD_DATA}\n\
                 （里面应有 standard.idx、standard-0.bin 等和 text 文件夹，\n\
                 用 nsp-kit 里的 make-data.sh 生成）\n\n需要的数据版本：{}",
                expected_version()
            )
        } else {
            format!(
                "游戏数据与本程序不匹配，无法启动。\n\n{}\n\n需要的数据版本：{}\n\
                 请用与本程序同一版本的 nsp-kit 运行 make-data.sh，\n重新生成 data 文件夹并复制到 {SD_DATA}",
                problems.join("\n"),
                expected_version()
            )
        })
    }

    fn manifest_field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        text.lines().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k.trim() == key).then(|| v.trim())
        })
    }

    /// " (data 的版本：…)" from ASSETS_VERSION, or nothing.
    fn found_version(root: &Path) -> String {
        match std::fs::read_to_string(root.join("ASSETS_VERSION")) {
            Ok(text) => format!(
                "（data 的版本：{}，{} 个资源，清单 {}）",
                manifest_field(&text, "commit").unwrap_or("未知"),
                manifest_field(&text, "slots").unwrap_or("?"),
                manifest_field(&text, "list").unwrap_or("?")
            ),
            Err(_) => "（data 没有 ASSETS_VERSION）".into(),
        }
    }

    fn check_version(root: &Path) -> Option<String> {
        let Ok(text) = std::fs::read_to_string(root.join("ASSETS_VERSION")) else {
            return Some(format!(
                "{} 没有 ASSETS_VERSION，无法确认数据版本；资源数量相符，继续运行。\
                 可用 make-data.sh --update 补上。",
                root.display()
            ));
        };
        let list = manifest_field(&text, "list")
            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok());
        if list == Some(LIST_FINGERPRINT) {
            return None;
        }
        Some(format!(
            "数据版本与程序不一致{}，需要：{}。资源数量相符，继续运行；如画面或声音错乱，请重新生成 data 文件夹。",
            found_version(root),
            expected_version()
        ))
    }

    fn open(root: &Path) -> Result<Pack> {
        let mut index = Vec::new();
        File::open(root.join("standard.idx"))
            .with_context(|| format!("{}standard.idx", root.display()))?
            .read_to_end(&mut index)?;
        ensure!(
            index.len() >= 8 && &index[..4] == b"CLN1",
            "standard.idx 格式无效"
        );
        ensure!(
            index.len() == 8 + COUNT * 12,
            "standard.idx 有 {} 个资源，本程序需要 {COUNT} 个",
            index.len().saturating_sub(8) / 12
        );
        let word = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
        let count = word(&index[4..8]) as usize;
        ensure!((1..=64).contains(&count), "standard.idx 的 bank 数量无效");
        let mut banks = Vec::with_capacity(count);
        let mut lengths = Vec::with_capacity(count);
        for i in 0..count {
            let path = root.join(format!("standard-{i}.bin"));
            let file = File::open(&path).with_context(|| format!("缺少 {}", path.display()))?;
            lengths.push(file.metadata()?.len());
            banks.push(Mutex::new(file));
        }
        let mut ranges = Vec::with_capacity(COUNT);
        for row in index[8..].chunks_exact(12) {
            let (bank, start, length) = (word(&row[..4]), word(&row[4..8]), word(&row[8..]));
            ensure!(
                lengths
                    .get(bank as usize)
                    .is_some_and(|&len| u64::from(start) + u64::from(length) <= len),
                "standard-{bank}.bin 不完整（文件被截断或复制未完成）"
            );
            ranges.push((bank, start, length));
        }
        Ok(Pack {
            root: root.to_path_buf(),
            banks,
            ranges,
            resident: Mutex::new(HashMap::new()),
        })
    }

    fn read_slot(index: usize) -> Vec<u8> {
        let pack = PACK.get().expect("Switch asset banks mounted before use");
        let (bank, start, length) = pack.ranges[index];
        // 计时包在 bank 锁外面：持锁时打点会串行它要测的读取。因此这里的耗时
        // **含等 bank 锁的时间**，看 io-trace.txt 时要记得这一点。
        let traced = crate::io_trace_start();
        let bytes = {
            let mut file = pack.banks[bank as usize].lock().unwrap();
            let mut bytes = vec![0; length as usize];
            file.seek(SeekFrom::Start(u64::from(start)))
                .and_then(|_| file.read_exact(&mut bytes))
                .unwrap_or_else(|error| panic!("read asset slot {index}: {error}"));
            bytes
        };
        crate::io_trace_end(traced, &format!("slot {index}"), bytes.len());
        bytes
    }

    /// A slot's length, without reading it.
    pub fn slot_len(data: AssetData) -> usize {
        match data {
            AssetData::Embedded(bytes) => bytes.len(),
            AssetData::File(path) => bundled_file(path).len(),
            AssetData::Packed(index) => {
                PACK.get()
                    .expect("Switch asset banks mounted before use")
                    .ranges[index]
                    .2 as usize
            }
        }
    }

    /// `len` bytes from `offset` inside a slot (one picture of the ending film's banks).
    pub fn read_range(data: AssetData, offset: usize, len: usize) -> Vec<u8> {
        match data {
            AssetData::Embedded(bytes) => bytes[offset..offset + len].to_vec(),
            AssetData::File(path) => bundled_file(path)[offset..offset + len].to_vec(),
            AssetData::Packed(index) => {
                let pack = PACK.get().expect("Switch asset banks mounted before use");
                let (bank, start, length) = pack.ranges[index];
                assert!(
                    offset + len <= length as usize,
                    "range outside asset slot {index}"
                );
                let mut file = pack.banks[bank as usize].lock().unwrap();
                let mut bytes = vec![0; len];
                file.seek(SeekFrom::Start(u64::from(start) + offset as u64))
                    .and_then(|_| file.read_exact(&mut bytes))
                    .unwrap_or_else(|error| panic!("read asset slot {index}: {error}"));
                bytes
            }
        }
    }

    /// Bytes kept for the rest of the process. Audio must use [`load`] instead: a voice line
    /// or a BGM file passed through here is `Vec::leak`ed into [`Pack::resident`] and never
    /// returned, which is how a long session used to exhaust the console. Textures already
    /// go through [`load`].
    pub fn resolve(data: AssetData) -> &'static [u8] {
        match data {
            AssetData::Embedded(bytes) => bytes,
            AssetData::File(path) => bundled_file(path),
            AssetData::Packed(index) => {
                let pack = PACK.get().expect("Switch asset banks mounted before use");
                if let Some(bytes) = pack.resident.lock().unwrap().get(&index) {
                    return bytes;
                }
                let bytes: &'static [u8] = Vec::leak(read_slot(index));
                *pack.resident.lock().unwrap().entry(index).or_insert(bytes)
            }
        }
    }

    /// Bytes for one use: a texture upload reads its PNG/JPEG and drops it after decoding.
    pub fn load(data: AssetData) -> Cow<'static, [u8]> {
        match data {
            AssetData::Embedded(bytes) => Cow::Borrowed(bytes),
            AssetData::File(path) => Cow::Borrowed(bundled_file(path)),
            AssetData::Packed(index) => {
                let pack = PACK.get().expect("Switch asset banks mounted before use");
                if let Some(bytes) = pack.resident.lock().unwrap().get(&index) {
                    return Cow::Borrowed(bytes);
                }
                Cow::Owned(read_slot(index))
            }
        }
    }

    /// A plain file from the data folder by relative path (the original-game
    /// audio under `audio/`, which is gitignored and so cannot be bank slots
    /// assigned at build time). `None` when absent: silence, not an exit.
    pub fn read_data_file(path: &str) -> Option<Cow<'static, [u8]>> {
        let root = data_root()?;
        std::fs::read(root.join(path)).ok().map(Cow::Owned)
    }

    fn mounted_root() -> Result<&'static Path> {
        if PACK.get().is_none() {
            let _ = mount();
        }
        data_root().context("游戏数据尚未加载")
    }

    /// Large JSON copied by pack_assets.py under `text/`, parsed then dropped by the caller.
    ///
    /// A zlib copy named `<path>.z` is preferred when present; the plain file remains the
    /// fallback. fixed30 measured this decoder at 196.1 MiB/s on the console against about
    /// 50 MiB/s from the card, while the four start-up JSON documents pack to about a tenth.
    /// Read and decode times are separate so a future regression cannot hide behind a total.
    pub fn read_text(path: &str) -> Result<Cow<'static, str>> {
        let file = mounted_root()?.join("text").join(path);
        let packed = file.with_file_name(format!(
            "{}.z",
            file.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
        let packed_started = std::time::Instant::now();
        let traced = crate::io_trace_start();
        match std::fs::read(&packed) {
            Ok(bytes) => {
                let packed_len = bytes.len();
                let read_secs = packed_started.elapsed().as_secs_f64();
                crate::io_trace_end(traced, &format!("{path}.z"), packed_len);
                let decode_started = std::time::Instant::now();
                let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&bytes)
                    .map_err(|error| anyhow::anyhow!("解压 {}: {error:?}", packed.display()))?;
                let decode_secs = decode_started.elapsed().as_secs_f64();
                drop(bytes);
                let text = String::from_utf8(raw)
                    .with_context(|| format!("{} 不是 UTF-8", packed.display()))?;
                crate::startup_mark(&format!(
                    "  读取 {path}.z {:.2} MB 用时 {read_secs:.3}s，解压到 {:.2} MB 用时 {decode_secs:.3}s，合计 {:.3}s",
                    packed_len as f64 / 1048576.0,
                    text.len() as f64 / 1048576.0,
                    packed_started.elapsed().as_secs_f64()
                ));
                return Ok(Cow::Owned(text));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                crate::io_trace_end(traced, &format!("{path}.z（不存在）"), 0);
            }
            Err(error) => {
                return Err(error).with_context(|| format!("读取 {}", packed.display()));
            }
        }
        let started = std::time::Instant::now();
        let traced = crate::io_trace_start();
        let text =
            std::fs::read_to_string(&file).with_context(|| format!("读取 {}", file.display()))?;
        crate::io_trace_end(traced, path, text.len());
        crate::startup_mark(&format!(
            "  读取 {path} {:.1} MB 用时 {:.2}s",
            text.len() as f64 / 1048576.0,
            started.elapsed().as_secs_f64()
        ));
        Ok(Cow::Owned(text))
    }

    /// A `bundled_bytes!` file from `text/`, read once and kept (fonts, start-up artwork).
    /// The card is read outside the cache lock: holding it across the read made the font thread
    /// and the renderer wait on each other. A path being read is claimed in `FILE_LOADING`, so a
    /// second thread asking for the same file waits for the first instead of reading it again;
    /// different files are still read in parallel.
    pub fn bundled_file(path: &'static str) -> &'static [u8] {
        loop {
            if let Some(&bytes) = FILE_CACHE
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|cache| cache.get(path))
            {
                return bytes;
            }
            {
                let mut loading = FILE_LOADING.lock().unwrap();
                if loading.contains(&path) {
                    drop(loading);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                loading.push(path);
            }
            let file = mounted_root()
                .unwrap_or_else(|error| panic!("{path}: {error:#}"))
                .join("text")
                .join(path);
            let started = std::time::Instant::now();
            let traced = crate::io_trace_start();
            let bytes = std::fs::read(&file)
                .unwrap_or_else(|error| panic!("读取 {}: {error}", file.display()));
            crate::io_trace_end(traced, path, bytes.len());
            if bytes.len() > 1 << 20 {
                crate::startup_mark(&format!(
                    "  读取 {path} {:.1} MB 用时 {:.2}s",
                    bytes.len() as f64 / 1048576.0,
                    started.elapsed().as_secs_f64()
                ));
            }
            let bytes: &'static [u8] = Vec::leak(bytes);
            let kept = {
                let mut cache = FILE_CACHE.lock().unwrap();
                *cache
                    .get_or_insert_with(HashMap::new)
                    .entry(path)
                    .or_insert(bytes)
            };
            FILE_LOADING
                .lock()
                .unwrap()
                .retain(|&claimed| claimed != path);
            return kept;
        }
    }

    /// 裸读与 zlib 解码吞吐基准（`io-bench` 开关）。裸读用同一个文件几种读法各读一遍，
    /// 最后一遍重复第一种读法，用来暴露卡/控制器的缓存效应——否则后几种读法可能只是
    /// 因为读过了才更快，会把结论带偏。
    ///
    /// zlib 用刚读出的真实 JSON 在机内压缩再解压，不需要额外测试文件。74a5d6d 的 `.z`
    /// 试验只记了总时长，901aeed 又只说「比直接读慢」，无法分辨卡读取与解码各占多少；
    /// 这里把两者分开。压缩本身可能数秒，仅诊断开关下执行。
    pub fn bench_read() {
        let root = match mounted_root() {
            Ok(root) => root,
            Err(error) => {
                crate::startup_mark(&format!("读吞吐基准无法确定数据目录：{error:#}"));
                return;
            }
        };
        // read_text 的调用参数带 assets/；真实路径是 text/assets/story/...。fixed29 漏掉
        // 这一层，metadata 失败后静默返回，所以日志只有「读吞吐基准=开」而没有测量行。
        const PATH: &str = "assets/story/japanese.json";
        let file = root.join("text").join(PATH);
        let meta = match std::fs::metadata(&file) {
            Ok(meta) => meta,
            Err(error) => {
                crate::startup_mark(&format!("读吞吐基准找不到 {}：{error}", file.display()));
                return;
            }
        };
        let size = meta.len() as usize;
        if size == 0 {
            return;
        }
        crate::startup_mark(&format!("读吞吐基准 {PATH} {:.2}MB", size as f64 / 1048576.0));
        let report = |name: &str, bytes: usize, took: std::time::Duration| {
            let secs = took.as_secs_f64();
            let rate = if secs > 0.0 {
                bytes as f64 / 1048576.0 / secs
            } else {
                0.0
            };
            crate::startup_mark(&format!("  {name}: {bytes}B {secs:.3}s {rate:.1}MB/s"));
        };
        let t = std::time::Instant::now();
        let n = std::fs::read_to_string(&file).map(|s| s.len()).unwrap_or(0);
        report("read_to_string（现用）", n, t.elapsed());
        let t = std::time::Instant::now();
        let n = std::fs::File::open(&file)
            .ok()
            .and_then(|mut f| {
                let mut v = Vec::with_capacity(size);
                f.read_to_end(&mut v).ok().map(|_| v.len())
            })
            .unwrap_or(0);
        report("预留容量 read_to_end", n, t.elapsed());
        let t = std::time::Instant::now();
        let n = std::fs::File::open(&file)
            .ok()
            .and_then(|f| {
                let mut r = std::io::BufReader::with_capacity(1 << 20, f);
                let mut v = Vec::with_capacity(size);
                r.read_to_end(&mut v).ok().map(|_| v.len())
            })
            .unwrap_or(0);
        report("1MB BufReader", n, t.elapsed());
        let t = std::time::Instant::now();
        let n = std::fs::read_to_string(&file).map(|s| s.len()).unwrap_or(0);
        report("read_to_string（第二遍）", n, t.elapsed());

        let raw = match std::fs::read(&file) {
            Ok(raw) => raw,
            Err(error) => {
                crate::startup_mark(&format!("zlib 基准读取失败 {}：{error}", file.display()));
                return;
            }
        };
        crate::startup_mark("zlib 基准：机内压缩同一份 JSON（这一步可能数秒）");
        let t = std::time::Instant::now();
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let compress_secs = t.elapsed().as_secs_f64();
        crate::startup_mark(&format!(
            "  zlib 压缩：{:.2}MB -> {:.2}MB（{:.2}x），{compress_secs:.3}s",
            raw.len() as f64 / 1048576.0,
            packed.len() as f64 / 1048576.0,
            raw.len() as f64 / packed.len().max(1) as f64
        ));
        let t = std::time::Instant::now();
        let decoded = miniz_oxide::inflate::decompress_to_vec_zlib(&packed);
        let decode_time = t.elapsed();
        match decoded {
            Ok(decoded) if decoded.as_slice() == raw.as_slice() => {
                report("miniz_oxide zlib 解压（字节校验一致）", raw.len(), decode_time);
            }
            Ok(decoded) => crate::startup_mark(&format!(
                "  zlib 解压校验失败：原 {}B，解出 {}B 且内容不同",
                raw.len(),
                decoded.len()
            )),
            Err(error) => crate::startup_mark(&format!("  zlib 解压失败：{error:?}")),
        }
    }

    /// `(resident slot bytes, file-cache bytes)` for the play-time memory log. Resident slots
    /// are leaked for the process lifetime; the file cache holds fonts and the title track.
    pub fn cache_bytes() -> (u64, u64) {
        let resident = PACK
            .get()
            .map(|pack| {
                pack.resident
                    .lock()
                    .unwrap()
                    .values()
                    .map(|bytes| bytes.len() as u64)
                    .sum()
            })
            .unwrap_or(0);
        let files = FILE_CACHE
            .lock()
            .unwrap()
            .as_ref()
            .map(|cache| cache.values().map(|bytes| bytes.len() as u64).sum())
            .unwrap_or(0);
        (resident, files)
    }
}
