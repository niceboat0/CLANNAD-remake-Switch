//! Manifest of one completed import, stored beside the remake saves.
//!
//! The file sits outside the save schema: remake slots keep their format, and
//! the archive screen reads this sidecar to badge imported cards.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// File name inside the story save directory.
pub const FILE_NAME: &str = "import-manifest.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub version: u32,
    /// RFC 3339 timestamp of the import.
    pub imported_at: String,
    pub source: SourceInfo,
    pub slots: Vec<SlotRecord>,
    pub progress: ProgressRecord,
    #[serde(default)]
    pub skipped: Vec<SkipRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourceInfo {
    /// Always `siglus` for now.
    pub layout: String,
    pub save_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_stats: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SlotRecord {
    /// Remake slot number that received the save.
    pub slot: usize,
    /// Original file number (`0040.sav` -> 40).
    pub source_index: u32,
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProgressRecord {
    pub flags: usize,
    pub achievements: usize,
    pub cg: usize,
    pub music: usize,
    pub read_nodes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkipRecord {
    pub source_index: u32,
    pub reason: String,
}

impl Manifest {
    pub fn path(save_dir: &Path) -> PathBuf {
        save_dir.join(FILE_NAME)
    }

    /// Read the sidecar, treating any damage as "no manifest".
    pub fn load(save_dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(Self::path(save_dir)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save(&self, save_dir: &Path) -> Result<()> {
        let path = Self::path(save_dir);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("无法创建 {}", parent.display()))?;
        }
        let temporary = save_dir.join(format!("{FILE_NAME}.tmp"));
        let bytes = serde_json::to_vec_pretty(self)?;
        std::fs::write(&temporary, bytes)
            .with_context(|| format!("无法写入 {}", temporary.display()))?;
        std::fs::rename(&temporary, &path)
            .with_context(|| format!("无法替换 {}", path.display()))?;
        Ok(())
    }

    /// Slots this manifest placed, for the archive badge.
    pub fn imported_slots(&self) -> BTreeSet<usize> {
        self.slots.iter().map(|record| record.slot).collect()
    }

    /// True when any earlier import touched `slot`.
    pub fn covers(save_dir: &Path, slot: usize) -> bool {
        Self::load(save_dir).is_some_and(|manifest| manifest.imported_slots().contains(&slot))
    }
}
