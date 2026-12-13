//! `global.sav`: account-wide progress shared by every slot.

use super::lzss;
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// Masked payload starts after a 12-byte header in the Chinese Steam release.
const PAYLOAD_OFFSET: usize = 12;
const STRING_COUNT: usize = 702;
const CG_COUNT: usize = 1000;
const BGM_COUNT: usize = 51;

/// Offsets inside the decoded 31,480-byte buffer.
const GLOBAL_ARRAY: usize = 0x0010;
const STRING_TABLE: usize = 0x5d_e0;
const CG_TABLE: usize = 0x68_ec;
const BGM_TABLE: usize = 0x78_98;

/// Size of the `g[]` story-flag array.
const GLOBAL_SLOT_CAPACITY: usize = 2000;

#[derive(Debug, Clone, Default)]
pub struct Global {
    /// `g[0..2000]` story flags.
    pub g: Vec<i32>,
    /// `cg_table[0..1000]` indexed by `mode.cgm` flag numbers.
    pub cg: Vec<i32>,
    /// `bgm_table[0..51]` indexed by `Gameexe.ini` `#BGM.NNN` order.
    pub bgm: Vec<i32>,
    /// The non-empty character-name strings (family name, given name).
    pub names: Vec<String>,
}

impl Global {
    pub fn read(path: &Path, mask: &[u8; 256]) -> Result<Self> {
        let decoded = lzss::read(path, PAYLOAD_OFFSET, mask, "global.sav")?;
        Self::parse(&decoded)
    }

    pub fn parse(decoded: &[u8]) -> Result<Self> {
        validate(decoded)?;
        let g = read_ints(decoded, GLOBAL_ARRAY, GLOBAL_SLOT_CAPACITY, "g")?;
        let cg = read_ints(decoded, CG_TABLE, CG_COUNT, "cg_table")?;
        let bgm = read_ints(decoded, BGM_TABLE, BGM_COUNT, "bgm_table")?;
        let names = read_strings(decoded, STRING_TABLE, STRING_COUNT)?;
        Ok(Self {
            g,
            cg,
            bgm,
            names: names.into_iter().filter(|name| !name.is_empty()).collect(),
        })
    }

    /// Values for the indices the remake exposes as permanent story flags.
    pub fn flags(&self, mapping: &BTreeMap<String, i32>) -> BTreeMap<String, i32> {
        let mut out = BTreeMap::new();
        for (name, &index) in mapping {
            let Ok(index) = usize::try_from(index) else {
                continue;
            };
            if let Some(&value) = self.g.get(index) {
                if value != 0 {
                    out.insert(name.clone(), value);
                }
            }
        }
        out
    }
}

fn read_ints(bytes: &[u8], at: usize, count: usize, label: &str) -> Result<Vec<i32>> {
    ensure!(at + count * 4 <= bytes.len(), "{label} 表超出存档长度");
    Ok((0..count)
        .map(|i| {
            let start = at + i * 4;
            i32::from_le_bytes(bytes[start..start + 4].try_into().unwrap())
        })
        .collect())
}

fn read_strings(bytes: &[u8], at: usize, count: usize) -> Result<Vec<String>> {
    let mut cursor = at + 8; // `(next, count)` prefix
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        ensure!(cursor + 4 <= bytes.len(), "字符串表被截断");
        let length = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
        cursor += 4;
        let end = length
            .checked_mul(2)
            .and_then(|len| cursor.checked_add(len))
            .context("字符串长度溢出")?;
        ensure!(end <= bytes.len(), "字符串表越界");
        let units: Vec<u16> = bytes[cursor..end]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        out.push(String::from_utf16(&units).context("字符串表含无效 UTF-16")?);
        cursor = end;
    }
    Ok(out)
}

/// Achievement ids carried by `g[100..=121]`, plus the counter stored at `g[122]`.
pub fn achievement_bits(global: &Global) -> Result<(Vec<u8>, usize)> {
    let slice = global.g.get(100..123).context("g[] 长度不足以容纳成就位")?;
    // `g[100]` is not an achievement slot: achievement `N` lives in `g[100 + N]`,
    // so the id equals the offset from `g[100]`. Reading one slot late dropped
    // the prologue achievement and invented a 23rd one.
    let unlocked: Vec<u8> = slice
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, value)| **value != 0)
        .map(|(offset, _)| offset as u8)
        .collect();
    let count = unlocked.len();
    Ok((unlocked, count))
}

/// Reject archives whose decoded size cannot hold the documented layout.
pub fn validate(decoded: &[u8]) -> Result<()> {
    const MIN_LEN: usize = BGM_TABLE + BGM_COUNT * 4;
    ensure!(
        decoded.len() >= MIN_LEN,
        "global.sav 解压后长度 {} 小于最小结构 {MIN_LEN}",
        decoded.len()
    );
    Ok(())
}
