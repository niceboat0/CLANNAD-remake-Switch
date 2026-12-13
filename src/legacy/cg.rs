//! `dat/mode.cgm`: the CG catalogue that indexes `cg_table`.

use super::lzss;
use anyhow::{ensure, Context, Result};
use std::path::Path;

/// Masked payload offset inside `mode.cgm`.
const PAYLOAD_OFFSET: usize = 32;
/// Fixed record: 32-byte ASCII name plus a `u32` flag number.
const RECORD: usize = 60;
const NAME: usize = 32;

#[derive(Debug, Clone)]
pub struct Entry {
    /// Upper-case resource name such as `FGNG01A`.
    pub name: String,
    /// Index into `global.sav`'s `cg_table`.
    pub flag: usize,
}

pub fn read(path: &Path, mask: &[u8; 256]) -> Result<Vec<Entry>> {
    let decoded = lzss::read(path, PAYLOAD_OFFSET, mask, "mode.cgm")?;
    parse(&decoded)
}

pub fn parse(decoded: &[u8]) -> Result<Vec<Entry>> {
    ensure!(
        decoded.len() % RECORD == 0,
        "mode.cgm 长度 {} 不是 {RECORD} 的整数倍",
        decoded.len()
    );
    let mut out = Vec::with_capacity(decoded.len() / RECORD);
    for record in decoded.chunks_exact(RECORD) {
        let end = record[..NAME]
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(NAME);
        let name = std::str::from_utf8(&record[..end])
            .context("mode.cgm 条目名不是 ASCII")?
            .trim()
            .to_ascii_uppercase();
        if name.is_empty() {
            continue;
        }
        let flag = u32::from_le_bytes(record[NAME..NAME + 4].try_into().unwrap()) as usize;
        out.push(Entry { name, flag });
    }
    Ok(out)
}

/// CG resource names the original had unlocked, in catalogue order.
pub fn unlocked_names(entries: &[Entry], cg_table: &[i32]) -> Vec<String> {
    let mut out = Vec::new();
    for entry in entries {
        if cg_table.get(entry.flag).copied().unwrap_or(0) != 0 {
            out.push(entry.name.clone());
        }
    }
    out
}
