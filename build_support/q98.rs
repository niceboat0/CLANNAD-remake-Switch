//! The standard portrait payload is 2x WebP. Layout, paths and HD packs
//! continue to refer to the original PNG, including aliases.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

pub struct Portraits {
    root: PathBuf,
    manifest: Value,
}

impl Portraits {
    pub fn load(base: &Path) -> Self {
        println!("cargo:rerun-if-changed=assets/art-q98");
        let root = base.join("assets/art-q98");
        let manifest: Value = serde_json::from_slice(
            &fs::read(root.join("manifest.json")).expect("missing assets/art-q98/manifest.json"),
        )
        .expect("invalid Q98 manifest");
        assert!(
            manifest["format_version"] == 1
                && manifest["pack_id"] == "clannad-art-q98-2x"
                && manifest["webp_quality"] == 98
                && manifest["scale"] == 2
                && manifest["complete"] == true,
            "unsupported or incomplete Q98 portrait pack"
        );
        Self { root, manifest }
    }

    pub fn payload(&self, source: &str, size: [u32; 2], png_hash: &str) -> Option<PathBuf> {
        let key = source.replace('\\', "/");
        let Some(id) = self.manifest["source_map"][&key].as_str() else {
            println!("cargo:warning=No Q98 portrait for {source}, using PNG");
            return None;
        };
        let entry = &self.manifest["results"][id];
        // A newly edited sprite must never be hidden by a stale derivative.
        if entry["input_sha256"] != png_hash || entry["input_size"] != serde_json::json!(size) {
            println!("cargo:warning=Stale Q98 portrait for {source}, using PNG");
            return None;
        }
        let relative = Path::new(entry["path"].as_str().expect("Q98 WebP path"));
        assert!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
                && relative.extension().is_some_and(|ext| ext == "webp"),
            "invalid Q98 path for {source}"
        );
        let file = self.root.join(relative);
        let data = fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        // Our transparent portraits use a VP8X canvas. Its 24-bit dimensions
        // are little-endian and stored minus one.
        let edge = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], 0]) + 1;
        assert!(
            entry["status"] == "ready"
                && entry["bytes"] == data.len()
                && entry["size"] == serde_json::json!(size.map(|n| n * 2))
                && data.len() >= 30
                && &data[..4] == b"RIFF"
                && &data[8..16] == b"WEBPVP8X"
                && data[20] & 0x10 != 0
                && [edge(24), edge(27)] == size.map(|n| n * 2)
                && entry["sha256"] == format!("{:x}", Sha256::digest(&data)),
            "invalid Q98 portrait for {source}: {}",
            file.display()
        );
        Some(file)
    }
}
