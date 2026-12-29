use super::import::{Files, Progress};
use crate::{audio::original, render::original_art::g00};
use anyhow::{Context, Result, ensure};
use clannad_remake::content::Voices;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
struct Clip {
    path: Arc<PathBuf>,
    offset: u64,
    size: usize,
    ogg: bool,
}
pub struct Bank(HashMap<String, Clip>);

impl Voices for Bank {
    fn file(&self, id: &str) -> Option<&Path> {
        self.0.get(id).map(|clip| clip.path.as_path())
    }
    fn read(&self, id: &str) -> Result<Vec<u8>> {
        let c = self.0.get(id).context("找不到外传语音")?;
        let mut f = File::open(c.path.as_ref())?;
        f.seek(SeekFrom::Start(c.offset))?;
        let mut bytes = vec![0; c.size];
        f.read_exact(&mut bytes)?;
        if c.ogg {
            ensure!(bytes.starts_with(b"OggS"), "OVK 语音格式无效");
            Ok(bytes)
        } else {
            Ok(original::decode_nwa(&bytes)?)
        }
    }
}

pub fn voices(files: &Files, remake: &Path) -> Result<Bank> {
    let mut clips = HashMap::new();
    for (key, path) in files.iter().filter(|(k, _)| k.starts_with("koe/")) {
        let ogg = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ovk"));
        let stride = if ogg { 16 } else { 12 };
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        let mut header = [0; 4];
        f.read_exact(&mut header)?;
        let count = u32::from_le_bytes(header) as usize;
        ensure!((1..=50000).contains(&count), "语音库目录无效 {key}");
        let mut table = vec![0; stride * count];
        f.read_exact(&mut table)?;
        let path = Arc::new(path.clone());
        let stem = Path::new(key)
            .file_stem()
            .and_then(|s| s.to_str())
            .context("语音库名无效")?;
        for row in table.chunks_exact(stride) {
            let size = u32::from_le_bytes(row[0..4].try_into()?) as usize;
            let offset = u32::from_le_bytes(row[4..8].try_into()?) as u64;
            let number = u32::from_le_bytes(row[8..12].try_into()?);
            ensure!(
                (1..=32 << 20).contains(&size)
                    && offset >= 4 + table.len() as u64
                    && offset + size as u64 <= len,
                "语音库损坏 {key}"
            );
            let clip = Clip {
                path: path.clone(),
                offset,
                size,
                ogg,
            };
            ensure!(
                clips.insert((stem.to_owned(), number), clip).is_none(),
                "语音编号重复 {key}"
            );
        }
    }
    let index: HashMap<String, (String, u32)> =
        serde_json::from_slice(&fs::read(remake.join("clips.json"))?)?;
    let mut selected = HashMap::with_capacity(index.len());
    for (id, key) in index {
        selected.insert(
            id.clone(),
            clips
                .get(&key)
                .with_context(|| format!("原版语音缺失 {id}"))?
                .clone(),
        );
    }
    Ok(Bank(selected))
}

#[cfg(not(target_os = "horizon"))]
fn opening(source: &Path, out: &Path) -> Result<()> {
    let video = out.join("op00.mjpg");
    let result = original::ffmpeg()
        .args([
            "-y",
            "-v",
            "error",
            "-nostdin",
            "-c:v",
            "mpeg1video",
            "-c:a",
            "mp2",
            "-i",
        ])
        .arg(source)
        .args([
            "-map", "0:v:0", "-vf", "fps=30", "-c:v", "mjpeg", "-threads", "2", "-q:v", "2", "-f",
            "mjpeg",
        ])
        .arg(&video)
        .args(["-map", "0:a:0", "-c:a", "pcm_s16le"])
        .arg(out.join("op00.wav"))
        .status()
        .context("无法启动片头转换工具，请检查 tools/ffmpeg")?;
    ensure!(
        result.success(),
        "片头转换失败，请检查磁盘空间和 tools/ffmpeg"
    );
    let bytes = fs::read(video)?;
    let mut sizes = String::new();
    let mut start = 0;
    for (i, w) in bytes.windows(4).enumerate() {
        if w == [0xff, 0xd9, 0xff, 0xd8] {
            sizes.push_str(&format!("{}\n", i + 2 - start));
            start = i + 2;
        }
    }
    sizes.push_str(&format!("{}\n", bytes.len() - start));
    ensure!(
        bytes.starts_with(&[0xff, 0xd8])
            && bytes.ends_with(&[0xff, 0xd9])
            && sizes.lines().count() == clannad_remake::content::TOMOYO_OPENING_FRAMES,
        "片头影片不完整"
    );
    fs::write(out.join("op00.sizes"), sizes)?;
    Ok(())
}

/// Parses `op00.sizes`, enforcing the exact frame count and sane lengths.
#[cfg(any(target_os = "horizon", test))]
pub(super) fn parse_opening_sizes(text: &str) -> Result<Vec<usize>> {
    let sizes = text
        .lines()
        .map(|line| {
            line.trim()
                .parse::<usize>()
                .with_context(|| format!("片头帧长度无效：{line:?}"))
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        sizes.len() == clannad_remake::content::TOMOYO_OPENING_FRAMES,
        "片头影片帧数不正确：需要 {} 帧，实际 {} 帧",
        clannad_remake::content::TOMOYO_OPENING_FRAMES,
        sizes.len()
    );
    ensure!(
        sizes.iter().all(|&size| size >= 4),
        "片头帧长度无效"
    );
    Ok(sizes)
}

/// Copies the opening MJPEG stream frame by frame after checking the JPEG
/// delimiters, without loading a whole movie into memory.
#[cfg(any(target_os = "horizon", test))]
pub(super) fn copy_opening_video(
    video: &mut impl Read,
    sizes: &[usize],
    out: &mut impl std::io::Write,
) -> Result<()> {
    let mut buffer = vec![0u8; 64 * 1024];
    for (index, &size) in sizes.iter().enumerate() {
        ensure!(size >= 4, "片头第 {} 帧长度无效", index + 1);
        let mut head = [0u8; 2];
        video
            .read_exact(&mut head)
            .with_context(|| format!("片头第 {} 帧不完整", index + 1))?;
        ensure!(
            head == [0xff, 0xd8],
            "片头第 {} 帧缺少 JPEG 起始标记",
            index + 1
        );
        out.write_all(&head)?;
        let mut middle = size - 4;
        while middle > 0 {
            let want = middle.min(buffer.len());
            video
                .read_exact(&mut buffer[..want])
                .with_context(|| format!("片头第 {} 帧不完整", index + 1))?;
            out.write_all(&buffer[..want])?;
            middle -= want;
        }
        let mut tail = [0u8; 2];
        video
            .read_exact(&mut tail)
            .with_context(|| format!("片头第 {} 帧不完整", index + 1))?;
        ensure!(
            tail == [0xff, 0xd9],
            "片头第 {} 帧缺少 JPEG 结束标记",
            index + 1
        );
        out.write_all(&tail)?;
    }
    Ok(())
}

#[cfg(any(target_os = "horizon", test))]
fn validate_wav_header(header: &[u8]) -> Result<()> {
    ensure!(
        header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"WAVE",
        "片头音轨不是有效的 WAV 文件"
    );
    Ok(())
}

/// Location of the player-preprocessed 《智代 After》 opening on the SD card.
#[cfg(target_os = "horizon")]
pub(super) const PREPARED_OPENING_DIR: &str = "tomoyo-opening";

/// Returns the three files produced by `prepare-original.py --tomoyo-opening`.
#[cfg(target_os = "horizon")]
pub(super) fn prepared_opening_sources() -> Result<[PathBuf; 3]> {
    let dir = Path::new(clannad_remake::switch::SD_ROOT).join(PREPARED_OPENING_DIR);
    let files = ["op00.mjpg", "op00.wav", "op00.sizes"].map(|name| dir.join(name));
    for file in &files {
        if !file.is_file() {
            eprintln!(
                "缺少《智代 After》片头预处理文件 {}。请在电脑上运行 prepare-original.py --tomoyo-opening <《智代 After》原版目录> tomoyo-opening，并把生成的 tomoyo-opening 文件夹复制到 SD 卡的 switch/clannad-remake/",
                file.display()
            );
            // Keep the bridge message under its 48-character display limit.
            anyhow::bail!("缺少片头预处理文件：请在电脑运行 prepare-original.py（见 README）");
        }
    }
    Ok(files)
}

#[cfg(target_os = "horizon")]
fn opening_from_sd(out: &Path) -> Result<()> {
    use std::io::Write as _;
    let [video_path, wav_path, sizes_path] = prepared_opening_sources()?;
    let sizes_text = fs::read_to_string(&sizes_path)
        .with_context(|| format!("无法读取片头索引 {}", sizes_path.display()))?;
    let sizes = parse_opening_sizes(&sizes_text)?;
    let total = sizes
        .iter()
        .try_fold(0u64, |total, &size| total.checked_add(size as u64))
        .context("片头索引总长溢出")?;
    let actual = fs::metadata(&video_path)
        .with_context(|| format!("无法读取片头影片 {}", video_path.display()))?
        .len();
    ensure!(
        actual == total,
        "片头索引与影片长度不一致：索引 {total} 字节，影片 {actual} 字节"
    );
    fs::create_dir_all(out)?;
    let mut video = File::open(&video_path)?;
    let mut out_video = File::create(out.join("op00.mjpg"))?;
    copy_opening_video(&mut video, &sizes, &mut out_video)?;
    out_video.sync_all()?;
    let mut extra = [0u8; 1];
    ensure!(video.read(&mut extra)? == 0, "片头影片包含索引之外的数据");
    drop(video);

    let mut wav = File::open(&wav_path)?;
    let mut header = [0u8; 12];
    wav.read_exact(&mut header)
        .with_context(|| format!("无法读取片头音轨 {}", wav_path.display()))?;
    validate_wav_header(&header)?;
    let mut out_wav = File::create(out.join("op00.wav"))?;
    out_wav.write_all(&header)?;
    std::io::copy(&mut wav, &mut out_wav)?;
    out_wav.sync_all()?;
    fs::write(out.join("op00.sizes"), &sizes_text)?;
    Ok(())
}

pub fn prepare(
    files: &Files,
    remake: &Path,
    tmp: &Path,
    layout: &mut Value,
    progress: Progress,
) -> Result<()> {
    progress("正在导入《智代 After》画面素材…");
    let images: HashMap<String, (String, usize)> =
        serde_json::from_slice(&fs::read(remake.join("images.json"))?)?;
    for (id, (key, cut)) in images {
        ensure!(
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "画面资源编号无效 {id}"
        );
        let raw = fs::read(files.get(&key).context("画面资源缺失")?)?;
        let mut img = g00::decode(&raw, cut).with_context(|| format!("无法导入画面 {id}"))?;
        if key == "g00/s_tmz01.g00" && img.dimensions() == (800, 2400) {
            ensure!(cut < 4, "画面索引无效");
            img = image::imageops::crop_imm(&img, 0, 600 * cut as u32, 800, 600).to_image();
        }
        img.save(tmp.join("images").join(format!("{id}.png")))?;
    }
    progress("正在导入《智代 After》音乐和音效…");
    for (kind, dir) in [("music", "bgm"), ("effects", "wav")] {
        for (id, value) in layout[kind].as_object_mut().context("音频索引无效")? {
            if id == "OP00" {
                continue;
            }
            let key = value.as_str().context("音频路径无效")?;
            let path = files.get(key).with_context(|| format!("缺少音频 {id}"))?;
            let name = Path::new(key)
                .file_stem()
                .and_then(|s| s.to_str())
                .context("音频名无效")?;
            let dest = format!("{dir}/{name}.wav");
            let data = fs::read(path)?;
            let wav = if key.ends_with(".nwa") {
                original::decode_nwa(&data).with_context(|| format!("无法导入音频 {id}"))?
            } else {
                data
            };
            ensure!(wav.starts_with(b"RIFF"), "音频格式无效 {id}");
            fs::write(tmp.join(&dest), wav)?;
            *value = Value::String(dest);
        }
    }
    #[cfg(target_os = "horizon")]
    {
        progress("正在准备 SD 卡上的《智代 After》片头…");
        opening_from_sd(&tmp.join("opening")).map_err(|error| {
            eprintln!("《智代 After》片头预处理失败：{error:#}");
            anyhow::anyhow!("片头预处理文件无效：请重新运行 prepare-original.py（见 README）")
        })
    }
    #[cfg(not(target_os = "horizon"))]
    {
        progress("正在转换《智代 After》片头，首次导入需要一些时间…");
        opening(
            files.get("mov/op00.mpg").context("缺少片头影片")?,
            &tmp.join("opening"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_opening_validates_frame_count_and_jpeg_markers() {
        let frames = clannad_remake::content::TOMOYO_OPENING_FRAMES;
        let text = format!("{}\n", 5).repeat(frames);
        let sizes = parse_opening_sizes(&text).unwrap();
        assert_eq!(sizes.len(), frames);
        let mut movie = Vec::new();
        for index in 0..sizes.len() {
            movie.extend_from_slice(&[0xff, 0xd8, index as u8, 0xff, 0xd9]);
        }
        let mut copied = Vec::new();
        let mut reader = movie.as_slice();
        copy_opening_video(&mut reader, &sizes, &mut copied).unwrap();
        assert_eq!(copied, movie);

        assert!(parse_opening_sizes("5\n").is_err());
        let too_many = format!("{}\n", 5).repeat(frames + 1);
        assert!(parse_opening_sizes(&too_many).is_err());
        assert!(parse_opening_sizes("not-a-size\n").is_err());

        let mut truncated = movie.clone();
        truncated.pop();
        let mut reader = truncated.as_slice();
        assert!(copy_opening_video(&mut reader, &sizes, &mut Vec::new()).is_err());

        let mut bad_head = movie.clone();
        bad_head[0] = 0;
        let mut reader = bad_head.as_slice();
        assert!(copy_opening_video(&mut reader, &sizes, &mut Vec::new()).is_err());

        let mut bad_tail = movie.clone();
        let end = bad_tail.len() - 1;
        bad_tail[end] = 0;
        let mut reader = bad_tail.as_slice();
        assert!(copy_opening_video(&mut reader, &sizes, &mut Vec::new()).is_err());
    }

    #[test]
    fn prepared_opening_audio_requires_wav_header() {
        assert!(validate_wav_header(b"RIFF\x24\x00\x00\x00WAVEfmt ").is_ok());
        assert!(validate_wav_header(b"OggS\x00\x00\x00\x00\x00\x00\x00\x00").is_err());
        assert!(validate_wav_header(b"RIFF").is_err());
    }
}
