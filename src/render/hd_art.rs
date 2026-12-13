//! Optional per-image overrides. Geometry and UVs always come from the bundled art.
mod import;
pub(crate) use import::{Progress, import_zips};

use anyhow::{Context, Result, ensure};
use image::{ImageDecoder, RgbaImage, codecs::webp::WebPDecoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    io::{Cursor, Read},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, LazyLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

include!(concat!(env!("OUT_DIR"), "/hd_sources.rs"));

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 8192;
const SCALES: [u32; 2] = [4, 2];

#[derive(Deserialize)]
struct Manifest {
    format_version: u32,
    pack_id: String,
    scale: u32,
    source_map: HashMap<String, String>,
    results: HashMap<String, Entry>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    path: PathBuf,
    status: String,
    lossless_verified: bool,
    bytes: u64,
    input_size: [u32; 2],
    size: [u32; 2],
    input_sha256: String,
    sha256: String,
    #[serde(default)]
    scale: Option<u32>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Entry {
    fn usable(&self, pack_scale: u32) -> bool {
        let scale = self.scale.unwrap_or(pack_scale);
        (scale == pack_scale || scale == 1)
            && self.status == "ready"
            && self.lossless_verified
            && (1..=MAX_FILE_BYTES).contains(&self.bytes)
            && valid_hash(&self.input_sha256)
            && valid_hash(&self.sha256)
            && self.path.extension().is_some_and(|ext| ext == "webp")
            && self
                .path
                .components()
                .all(|p| matches!(p, Component::Normal(_)))
            && self
                .input_size
                .iter()
                .zip(self.size)
                .all(|(&input, output)| {
                    (1..=MAX_IMAGE_EDGE).contains(&output)
                        && input.checked_mul(scale) == Some(output)
                })
    }

    fn verify<'a>(&self, bytes: &'a [u8]) -> Result<WebPDecoder<Cursor<&'a [u8]>>> {
        ensure!(
            bytes.len() as u64 == self.bytes && digest(bytes) == self.sha256,
            "图片校验失败"
        );
        let decoder = WebPDecoder::new(Cursor::new(bytes)).context("无法读取 WebP 图片")?;
        ensure!(decoder.dimensions() == self.size.into(), "图片尺寸不匹配");
        Ok(decoder)
    }
}

// One coverage slot per distinct source, regardless of aliases or part boundaries.
#[derive(Default)]
struct Catalogue {
    paths: BTreeMap<String, usize>,
    images: Vec<(String, [u32; 2])>,
    hashes: HashMap<String, usize>,
}

impl Catalogue {
    fn add(&mut self, path: &str, hash: &str, size: [u32; 2]) {
        let index = *self.hashes.entry(hash.to_owned()).or_insert_with(|| {
            self.images.push((hash.to_owned(), size));
            self.images.len() - 1
        });
        self.paths.insert(path.to_owned(), index);
    }

    fn resolve(&self, source: &str, entry: &Entry) -> Option<usize> {
        let &index = self.paths.get(source)?;
        let (hash, size) = &self.images[index];
        (entry.input_sha256 == *hash && entry.input_size == *size).then_some(index)
    }
}

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    let mut catalogue = Catalogue::default();
    for &(path, hash, size) in HD_SOURCES {
        catalogue.add(path, hash, size);
    }
    for (data, path) in super::base_textures() {
        if let (Some(data), Some(path)) = (data, path) {
            // These PNGs are not part of the generated chapter asset table.
            let bytes = clannad_remake::asset_data::load(data);
            let dim = |start| u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap());
            catalogue.add(path, &digest(&bytes), [dim(16), dim(20)]);
        }
    }
    catalogue
});

impl Manifest {
    fn read(reader: impl Read, scale: u32) -> Result<Self> {
        let mut bytes = Vec::new();
        reader.take(MAX_MANIFEST + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_MANIFEST, "高清清单过大");
        let manifest: Self = serde_json::from_slice(&bytes).context("高清清单格式不正确")?;
        ensure!(
            manifest.format_version == 1
                && manifest.scale == scale
                && manifest.pack_id == format!("clannad-art-animesharp-{scale}x"),
            "高清包版本或倍率不匹配"
        );
        Ok(manifest)
    }
}

struct Layer {
    path: PathBuf,
    entry: Entry,
    failed: AtomicBool,
}

impl Layer {
    fn bytes(&self) -> Result<Vec<u8>> {
        let file = fs::File::open(&self.path)?;
        ensure!(file.metadata()?.len() == self.entry.bytes, "图片大小不匹配");
        let mut bytes = Vec::new();
        file.take(self.entry.bytes + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn decode(&self, edge: u32) -> Result<RgbaImage> {
        let bytes = self.bytes()?;
        let decoder = self.entry.verify(&bytes)?;
        let (width, height) = decoder.dimensions();
        let rgba = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
        let largest = width.max(height);
        if largest <= edge {
            return Ok(rgba);
        }
        let scaled =
            |length| ((u64::from(length) * u64::from(edge) / u64::from(largest)) as u32).max(1);
        Ok(image::imageops::resize(
            &rgba,
            scaled(width),
            scaled(height),
            image::imageops::FilterType::Triangle,
        ))
    }
}

pub(crate) struct Pack {
    slots: Vec<Vec<Layer>>,
}

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) struct Coverage {
    pub total: usize,
    pub double: usize,
    pub quad: usize,
}

impl Coverage {
    pub fn installed(self) -> usize {
        self.double + self.quad
    }
    pub fn missing(self) -> usize {
        self.total - self.installed()
    }
}

#[cfg(not(target_os = "horizon"))]
fn managed_root() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("org", "springhill", "clannad-remake")
        .context("无法定位用户数据目录")?;
    Ok(dirs.data_local_dir().join("assets/art-upscaled/imported"))
}

/// No HD import library on the Switch (see INSTALLED below).
#[cfg(target_os = "horizon")]
fn managed_root() -> Result<PathBuf> {
    anyhow::bail!("Switch 没有高清导入库")
}

fn manual_roots() -> Vec<PathBuf> {
    let Ok(exe) = env::current_exe() else {
        return vec![];
    };
    let Some(dir) = exe.parent() else {
        return vec![];
    };
    let mut roots = vec![dir.join("assets/art-upscaled")];
    if let Some(target) = dir.parent()
        && target.file_name().is_some_and(|name| name == "target")
        && let Some(project) = target.parent()
    {
        roots.push(project.join("assets/art-upscaled"));
    }
    roots
}

impl Pack {
    fn load(catalogue: &Catalogue, managed: &[Entry], root: &Path, manual: &[PathBuf]) -> Self {
        let mut pack = Self {
            slots: (0..catalogue.images.len()).map(|_| Vec::new()).collect(),
        };
        for entry in managed {
            if let Some(index) = catalogue.hashes.get(&entry.input_sha256)
                && catalogue.images[*index].1 == entry.input_size
                && entry.path == Path::new(&format!("{}.webp", entry.sha256))
                && let Some(scale @ (1 | 2 | 4)) = entry.scale
                && entry.usable(scale)
            {
                pack.add(*index, root, entry.clone());
            }
        }
        for root in manual {
            for scale in SCALES {
                let dir = root.join(format!("{scale}x"));
                let Ok(dir) = dir.canonicalize() else {
                    continue;
                };
                let Ok(file) = fs::File::open(dir.join("manifest.json")) else {
                    continue;
                };
                let Ok(manifest) = Manifest::read(file, scale) else {
                    continue;
                };
                for (source, id) in manifest.source_map {
                    if let Some(entry) = manifest.results.get(&id)
                        && entry.usable(scale)
                        && let Some(index) = catalogue.resolve(&source, entry)
                    {
                        let mut layer = entry.clone();
                        layer.scale.get_or_insert(scale);
                        pack.add(index, &dir, layer);
                    }
                }
            }
        }
        for slot in &mut pack.slots {
            slot.sort_by_key(|layer| std::cmp::Reverse(layer.entry.scale));
        }
        pack
    }

    fn add(&mut self, index: usize, root: &Path, entry: Entry) {
        let Ok(path) = root.join(&entry.path).canonicalize() else {
            return;
        };
        if path.starts_with(root)
            && path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == entry.bytes)
            && !self.slots[index].iter().any(|l| l.path == path)
        {
            self.slots[index].push(Layer {
                path,
                entry,
                failed: AtomicBool::new(false),
            });
        }
    }

    #[cfg_attr(target_os = "horizon", allow(unreachable_code))]
    pub(super) fn entry(&self, source: &str) -> Option<usize> {
        // The Switch loads no HD pack; do not build the catalogue (it would read
        // every base image) just to answer "none".
        #[cfg(target_os = "horizon")]
        {
            let _ = source;
            return None;
        }
        CATALOGUE
            .paths
            .get(source)
            .copied()
            .filter(|&i| !self.slots[i].is_empty())
    }

    #[cfg(debug_assertions)]
    pub(super) fn path(&self, index: usize) -> &Path {
        let slot = &self.slots[index];
        &slot
            .iter()
            .find(|l| !l.failed.load(Ordering::Relaxed))
            .unwrap_or(&slot[0])
            .path
    }

    fn scale(&self, index: usize) -> u32 {
        self.slots
            .get(index)
            .and_then(|slot| {
                slot.iter()
                    .find(|l| !l.failed.load(Ordering::Relaxed))
                    .and_then(|l| l.entry.scale)
            })
            .unwrap_or(0)
    }

    pub(crate) fn coverage(&self) -> Coverage {
        let mut status = Coverage {
            total: self.slots.len(),
            ..Default::default()
        };
        for i in 0..status.total {
            match self.scale(i) {
                4 => status.quad += 1,
                2 => status.double += 1,
                _ => {}
            }
        }
        status
    }

    pub(crate) fn missing_paths(&self) -> impl Iterator<Item = &str> {
        CATALOGUE
            .paths
            .iter()
            .filter_map(|(path, &i)| (self.scale(i) < 2).then_some(path.as_str()))
    }

    pub(super) fn decode(&self, index: usize, edge: u32) -> Result<(RgbaImage, u32)> {
        for layer in &self.slots[index] {
            if layer.failed.load(Ordering::Relaxed) {
                continue;
            }
            match layer.decode(edge) {
                Ok(rgba) => return Ok((rgba, layer.entry.scale.unwrap())),
                Err(error) => {
                    eprintln!("HD fallback: {}: {error}", layer.path.display());
                    layer.failed.store(true, Ordering::Relaxed);
                }
            }
        }
        anyhow::bail!("没有可用的高清图")
    }
}

// Publishing a new immutable snapshot invalidates the GPU cache on its next frame.
// In-flight requests keep their old snapshot and cannot overwrite the new one.
static INSTALLED: LazyLock<RwLock<Arc<Pack>>> = LazyLock::new(|| {
    // The Switch build does not load the HD pack (2x/4x or single-image upgrades).
    // Settings does not offer it there, and probing the SD card / user-data dirs for
    // a manifest would be a dead entry point on the start-up path. Desktop keeps the
    // managed import library plus manual roots below.
    #[cfg(target_os = "horizon")]
    {
        return RwLock::new(Arc::new(Pack { slots: Vec::new() }));
    }
    #[allow(unreachable_code)]
    let root = managed_root().ok().and_then(|p| p.canonicalize().ok());
    let entries = root
        .as_deref()
        .and_then(|d| import::read_index(d).ok())
        .unwrap_or_default();
    let pack = Pack::load(
        &CATALOGUE,
        &entries,
        root.as_deref().unwrap_or(Path::new("")),
        &manual_roots(),
    );
    RwLock::new(Arc::new(pack))
});

pub(crate) fn installed() -> Arc<Pack> {
    INSTALLED.read().unwrap().clone()
}

pub(crate) fn available() -> bool {
    installed().coverage().installed() != 0
}
