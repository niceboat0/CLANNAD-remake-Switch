//! Read-only access to the player's local bilingual string tables.
//! File layout follows SiglusSceneScriptUtility 0.5.8, dbs.py (Jirehlov, 0BSD).
use crate::lzss;
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, path::Path};

pub const FILES: std::ops::RangeInclusive<u8> = 0..=20;

pub struct Line {
    pub who: String,
    pub ja: String,
    pub zh: String,
}
#[derive(Default)]
pub struct Catalogue(HashMap<u32, Line>);

fn word(data: &[u8], pos: usize) -> Result<usize> {
    let bytes = data
        .get(pos..)
        .and_then(|s| s.get(..4))
        .context("文本表截断")?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}
fn string(pool: &[u8], offset: usize) -> Result<String> {
    ensure!(offset.is_multiple_of(2), "文本位置未对齐");
    let bytes = pool.get(offset..).context("字符串位置越界")?;
    let mut units = Vec::new();
    for pair in bytes.chunks_exact(2).take(16384) {
        let ch = u16::from_le_bytes([pair[0], pair[1]]);
        if ch == 0 {
            return Ok(String::from_utf16(&units)?);
        }
        units.push(ch);
    }
    anyhow::bail!("字符串过长或未结束")
}

impl Catalogue {
    pub fn load(root: &Path, cancelled: impl Fn() -> bool) -> Result<Self> {
        let mut result = Self::default();
        for i in FILES {
            ensure!(!cancelled(), "已取消原版文本检查");
            let path = root.join(format!("dat/text{i:02}.dbs"));
            result
                .table(&path)
                .with_context(|| format!("原版文本表无效或缺失 {}", path.display()))?;
        }
        Ok(result)
    }

    fn table(&mut self, file: &Path) -> Result<()> {
        let mut data = lzss::read_file(file, 8 << 20)?;
        ensure!(word(&data, 0)? == 1, "需要官方中文版本的双语数据");
        let mut mask = [0u8; 256];
        for part in mask.chunks_exact_mut(4) {
            part.copy_from_slice(&0x89f4622du32.to_le_bytes());
        }
        // Only whole words participate in the outer DBS transform. The shared
        // container reader also masks trailing bytes, so cancel that last partial word.
        let end = data.len() & !3;
        for (i, byte) in data[end..].iter_mut().enumerate() {
            *byte ^= mask[i];
        }
        let mut table = lzss::container(&data, 4, &mask, "DBS")?;
        const TILE: [&[u8; 5]; 5] = [b"10011", b"00110", b"11101", b"00100", b"00011"];
        for (i, cell) in table.chunks_exact_mut(4).enumerate() {
            let key: u32 = if TILE[(i / 16) % 5][(i % 16) % 5] == b'1' {
                0x7190c70e
            } else {
                0x499bf135
            };
            for (byte, k) in cell.iter_mut().zip(key.to_le_bytes()) {
                *byte ^= k;
            }
        }
        let data = table.get(..word(&table, 0)?).context("文本表长度无效")?;
        let count = word(data, 4)?;
        let cols = word(data, 8)?;
        let start = word(data, 20)?;
        let pool = word(data, 24)?;
        ensure!(
            cols == 4
                && (1..=50000).contains(&count)
                && start >= 28
                && pool <= data.len()
                && start <= pool
                && count <= (pool - start) / 16,
            "文本列布局无效"
        );
        let mut budget = 8 << 20;
        for row in data[start..start + count * 16].chunks_exact(16) {
            let key = word(row, 12)? as u32;
            let field = |pos| string(&data[pool..], word(row, pos)?);
            let line = Line {
                who: field(0)?,
                ja: field(4)?,
                zh: field(8)?,
            };
            let used = line.who.len() + line.ja.len() + line.zh.len();
            ensure!(used <= budget, "文本表内容过大");
            budget -= used;
            self.0.insert(key, line);
        }
        Ok(())
    }

    pub fn line(&self, id: u32) -> Result<&Line> {
        self.0
            .get(&id)
            .with_context(|| format!("原版缺少文本编号 {id}"))
    }
    pub fn lines(&self, key: &str) -> Result<Vec<&Line>> {
        key.strip_prefix("@db:")
            .context("文本索引无效")?
            .split(',')
            .map(|s| self.line(s.parse()?))
            .collect()
    }
    pub fn resolve(&self, key: &str, japanese: bool) -> Result<String> {
        if !key.starts_with("@db:") {
            return Ok(key.to_owned());
        }
        let values = self.lines(key)?;
        Ok(values
            .iter()
            .map(|line| {
                if japanese {
                    line.ja.as_str()
                } else {
                    line.zh.as_str()
                }
            })
            .collect::<Vec<_>>()
            .join("　　"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_strings_and_unknown_keys() {
        assert!(string(&[1, 0], 0).is_err());
        assert!(string(&[0, 0], 1).is_err());
        assert!(string(&[0, 0], usize::MAX).is_err());
        assert!(Catalogue::default().resolve("@db:1", false).is_err());
    }
    #[test]
    fn parallel_uses_ids_in_order() {
        let mut db = Catalogue::default();
        for i in 1..=2 {
            db.0.insert(
                i,
                Line {
                    who: String::new(),
                    ja: format!("J{i}"),
                    zh: format!("Z{i}"),
                },
            );
        }
        assert_eq!(db.resolve("@db:2,1", true).unwrap(), "J2　　J1");
        assert_eq!(db.resolve("@db:1", false).unwrap(), "Z1");
        assert_eq!(db.resolve("label", false).unwrap(), "label");
    }
}
