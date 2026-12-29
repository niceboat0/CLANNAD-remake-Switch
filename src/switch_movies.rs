//! Seekable frame packs generated on the player's PC, outside the published RomFS.
use anyhow::{Context, Result, ensure};
use clannad_remake::movies::{MEMORY_COUNT, OPENING_COUNT, frame_file};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

struct Film {
    file: File,
    path: PathBuf,
    entries: Vec<(u64, usize)>,
}
fn path(root: &Path, id: &str) -> PathBuf {
    root.join(frame_file(id, 0)).with_extension("clmf")
}
impl Film {
    fn open(root: &Path, id: &str) -> Result<Self> {
        let path = path(root, id);
        let mut file = File::open(&path)
            .with_context(|| format!("需要重新准备原版影片 {}", path.display()))?;
        let count = match id {
            "OP00" => OPENING_COUNT,
            "SZZC" => MEMORY_COUNT,
            _ => anyhow::bail!("未知影片"),
        };
        let mut header = vec![0; 8 + count * 4];
        file.read_exact(&mut header)?;
        ensure!(
            &header[..4] == b"CLMF"
                && u32::from_le_bytes(header[4..8].try_into()?) as usize == count,
            "影片索引不匹配"
        );
        let mut offset = header.len() as u64;
        let mut entries = Vec::with_capacity(count);
        for bytes in header[8..].chunks_exact(4) {
            let n = u32::from_le_bytes(bytes.try_into()?) as usize;
            ensure!((1..=4 << 20).contains(&n), "影片帧大小无效");
            entries.push((offset, n));
            offset += n as u64;
        }
        ensure!(file.metadata()?.len() == offset, "影片不完整");
        Ok(Self {
            file,
            path,
            entries,
        })
    }
}
#[path = "movie_stream/playback.rs"]
mod playback;
pub(crate) use playback::Playback;

#[derive(Default)]
pub struct Player(Option<Film>);
impl Player {
    pub fn stop(&mut self) {
        self.0 = None
    }
    pub fn image(&mut self, root: &Path, id: &str, index: usize) -> Result<image::RgbaImage> {
        if self.0.as_ref().is_none_or(|f| f.path != path(root, id)) {
            self.0 = Some(Film::open(root, id)?)
        }
        let film = self.0.as_mut().unwrap();
        let &(offset, size) = film.entries.get(index).context("影片帧越界")?;
        film.file.seek(SeekFrom::Start(offset))?;
        let mut data = vec![0; size];
        film.file.read_exact(&mut data)?;
        let reader =
            image::ImageReader::with_format(std::io::Cursor::new(&data), image::ImageFormat::Jpeg);
        ensure!(
            reader.into_dimensions()? == if id == "OP00" { (960, 720) } else { (640, 480) },
            "影片尺寸不匹配"
        );
        Ok(image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg)?.into_rgba8())
    }
}
pub fn verify(root: &Path, cancel: &AtomicBool) -> Result<()> {
    for id in ["OP00", "SZZC"] {
        ensure!(!cancel.load(Ordering::Relaxed), "已取消检查");
        Player::default().image(root, id, 0)?;
    }
    Ok(())
}
