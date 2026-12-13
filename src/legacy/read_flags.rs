//! `read.sav`: per-scene read bitsets.
//!
//! The file stores one record per scene in `Scene.pck` order:
//! `(len:u32, name:UTF-16LE, byte_count:u32, bits[byte_count])`.

use super::lzss;
use anyhow::{ensure, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// Masked payload offset inside `read.sav`.
const PAYLOAD_OFFSET: usize = 16;

#[derive(Debug, Clone, Default)]
pub struct ReadFlags {
    /// Lower-case scene name to its raw bitset.
    pub scenes: BTreeMap<String, Vec<u8>>,
}

impl ReadFlags {
    pub fn read(path: &Path, mask: &[u8; 256]) -> Result<Self> {
        let decoded = lzss::read(path, PAYLOAD_OFFSET, mask, "read.sav")?;
        Self::parse(&decoded)
    }

    pub fn parse(decoded: &[u8]) -> Result<Self> {
        let mut scenes = BTreeMap::new();
        let mut cursor = 0usize;
        while cursor + 4 <= decoded.len() {
            let name_len =
                u32::from_le_bytes(decoded[cursor..cursor + 4].try_into().unwrap()) as usize;
            cursor += 4;
            // A zero or absurd name length means the record list ended.
            if name_len == 0 || name_len > 64 {
                break;
            }
            let name_end = cursor + name_len * 2;
            ensure!(name_end + 4 <= decoded.len(), "read.sav 场景名越界");
            let units: Vec<u16> = decoded[cursor..name_end]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let scene = String::from_utf16_lossy(&units).to_lowercase();
            cursor = name_end;
            let byte_count =
                u32::from_le_bytes(decoded[cursor..cursor + 4].try_into().unwrap()) as usize;
            cursor += 4;
            ensure!(
                cursor + byte_count <= decoded.len(),
                "read.sav 已读位图越界"
            );
            scenes.insert(scene, decoded[cursor..cursor + byte_count].to_vec());
            cursor += byte_count;
        }
        ensure!(!scenes.is_empty(), "read.sav 中没有可识别的场景记录");
        Ok(Self { scenes })
    }

    /// True when `(scene, line)` has been read.
    pub fn is_read(&self, scene: &str, line: u32) -> bool {
        let Some(bits) = self.scenes.get(&scene.to_lowercase()) else {
            return false;
        };
        let index = line as usize;
        let Some(&byte) = bits.get(index / 8) else {
            return false;
        };
        byte >> (index % 8) & 1 == 1
    }

    pub fn scene_count(&self) -> usize {
        self.scenes.len()
    }

    pub fn read_bit_count(&self) -> usize {
        self.scenes
            .values()
            .flat_map(|bits| bits.iter())
            .map(|byte| byte.count_ones() as usize)
            .sum()
    }
}
