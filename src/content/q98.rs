//! Bind the edition's logical source IDs to its shipped Q98 payloads.
//! Verify the entire set before retaining any bytes for the renderer.
use super::{Artwork, local};
use anyhow::{Context, Result, ensure};
use image::{ImageDecoder, codecs::webp::WebPDecoder};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

pub(super) const SCALE: u32 = 2;

#[derive(Deserialize)]
struct Pack {
    format_version: u32,
    pack_id: String,
    complete: bool,
    scale: u32,
    webp_quality: u8,
    results: HashMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    source: String,
    path: PathBuf,
    input_size: [u32; 2],
    input_sha256: String,
    size: [u32; 2],
    bytes: u64,
    sha256: String,
}

pub(super) struct DisplayFile {
    pub hash: String,
    /// SHA-256 of the shipped Q98 bytes (used to re-match HD packs).
    pub display_hash: String,
    pub size: [u32; 2],
    pub data: Vec<u8>,
}

pub(super) fn load(
    remake: &Path,
    layout: &[Artwork],
    retain: bool,
) -> Result<HashMap<String, DisplayFile>> {
    let mut pack: Pack = serde_json::from_slice(&fs::read(local(
        remake,
        Path::new("art-q98/manifest.json"),
    )?)?)
    .context("智代 After 美术清单无效")?;
    ensure!(
        pack.format_version == 1
            && pack.complete
            && pack.pack_id == "tomoyo-after-art-q98-2x"
            && pack.scale == SCALE
            && pack.webp_quality == 98,
        "智代 After 美术包版本不匹配"
    );
    let mut files = HashMap::new();
    for art in layout.iter().filter(|a| a.path.starts_with("art")) {
        let id = &art.resource;
        let item = pack
            .results
            .remove(id)
            .with_context(|| format!("智代 After 缺少 {id}"))?;
        let path = art.path.strip_prefix("art")?.with_extension("webp");
        ensure!(
            item.path == path
                && Path::new(&item.source) == Path::new("assets/tomoyo-after").join(&art.path)
                && item.input_sha256.len() == 64
                && item.input_sha256.bytes().all(|b| b.is_ascii_hexdigit())
                && item
                    .input_size
                    .iter()
                    .zip(item.size)
                    .all(|(&v, n)| n > 0 && n <= 8192 && v.checked_mul(SCALE) == Some(n)),
            "智代 After 素材记录不匹配 {id}"
        );
        let file = local(remake, &Path::new("art-q98").join(path))?;
        ensure!(
            (1..=64 * 1024 * 1024).contains(&item.bytes) && file.metadata()?.len() == item.bytes,
            "智代 After 素材长度错误 {id}"
        );
        let data = fs::read(file)?;
        ensure!(
            format!("{:x}", Sha256::digest(&data)) == item.sha256
                && WebPDecoder::new(Cursor::new(&data))?.dimensions() == item.size.into(),
            "智代 After 素材校验失败 {id}"
        );
        files.insert(
            id.clone(),
            DisplayFile {
                hash: item.input_sha256,
                display_hash: item.sha256,
                size: item.input_size,
                data: if retain { data } else { Vec::new() },
            },
        );
    }
    ensure!(
        !files.is_empty() && pack.results.is_empty(),
        "智代 After 美术清单与布局不一致"
    );
    Ok(files)
}
