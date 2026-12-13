//! Steam's local achievement cache.
//!
//! `appcache/stats/UserGameStats_<account>_324160.bin` is a binary VDF. Only
//! `cache/1/data` (a 32-bit unlock mask) and `cache/1/AchievementTimes` (seconds
//! since the Unix epoch) matter here.

use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::path::Path;

/// Type tags used by Steam's binary VDF format.
const TYPE_NESTED: u8 = 0x00;
const TYPE_STRING: u8 = 0x01;
const TYPE_INT32: u8 = 0x02;
const TYPE_END: u8 = 0x08;
const TYPE_UINT64: u8 = 0x07;
const TYPE_INT16: u8 = 0x0b;
const TYPE_UINT32: u8 = 0x0c;

#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Achievement id to unlock time in seconds since the Unix epoch.
    pub times: BTreeMap<u8, i64>,
    /// Raw bit mask, kept for cross-checking `times`.
    pub mask: i64,
}

impl Stats {
    pub fn read(path: &Path) -> Result<Self> {
        let raw =
            std::fs::read(path).with_context(|| format!("无法读取 {}", path.display()))?;
        Self::parse(&raw)
    }

    pub fn parse(raw: &[u8]) -> Result<Self> {
        let (root, _) = parse_map(raw, 0)?;
        let values = root
            .get("cache")
            .and_then(Value::as_map)
            .and_then(|cache| cache.get("1"))
            .and_then(Value::as_map)
            .context("Steam 统计文件缺少 cache/1 段")?;
        let mask = values
            .get("data")
            .and_then(Value::as_int)
            .context("Steam 统计文件缺少 data 位掩码")?;
        let mut times = BTreeMap::new();
        if let Some(entries) = values.get("AchievementTimes").and_then(Value::as_map) {
            for (key, value) in entries {
                let Ok(id) = key.parse::<u8>() else {
                    continue;
                };
                let Some(seconds) = value.as_int() else {
                    continue;
                };
                if seconds > 0 {
                    times.insert(id, seconds);
                }
            }
        }
        ensure!(
            !times.is_empty() || mask == 0,
            "Steam 统计文件有位掩码但没有解锁时间"
        );
        Ok(Self { times, mask })
    }

    /// Ids unlocked according to the mask, ascending.
    pub fn masked_ids(&self) -> Vec<u8> {
        (1..=32u8)
            .filter(|id| self.mask >> (id - 1) & 1 == 1)
            .collect()
    }

    /// Unlock time in milliseconds, if Steam recorded one.
    pub fn millis(&self, id: u8) -> Option<i64> {
        self.times.get(&id).map(|seconds| seconds * 1000)
    }
}

#[derive(Debug)]
enum Value {
    Map(BTreeMap<String, Value>),
    Text(String),
    Int(i64),
}

impl Value {
    fn as_map(&self) -> Option<&BTreeMap<String, Value>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }

    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Text(text) => text.parse().ok(),
            Self::Map(_) => None,
        }
    }
}

fn read_terminated(bytes: &[u8], cursor: &mut usize, label: &str) -> Result<String> {
    let end = bytes
        .get(*cursor..)
        .and_then(|rest| rest.iter().position(|&byte| byte == 0))
        .map(|offset| *cursor + offset)
        .with_context(|| format!("VDF {label}缺少终止符"))?;
    let text = String::from_utf8_lossy(&bytes[*cursor..end]).into_owned();
    *cursor = end + 1;
    Ok(text)
}

fn parse_map(bytes: &[u8], mut cursor: usize) -> Result<(BTreeMap<String, Value>, usize)> {
    let mut map = BTreeMap::new();
    loop {
        let Some(&tag) = bytes.get(cursor) else {
            break;
        };
        cursor += 1;
        if tag == TYPE_END {
            break;
        }
        let key = read_terminated(bytes, &mut cursor, "键名")?;
        let value = match tag {
            TYPE_NESTED => {
                let (nested, next) = parse_map(bytes, cursor)?;
                cursor = next;
                Value::Map(nested)
            }
            TYPE_STRING => Value::Text(read_terminated(bytes, &mut cursor, "字符串")?),
            TYPE_INT32 => Value::Int(i64::from(read_i32(bytes, &mut cursor)?)),
            TYPE_UINT32 => Value::Int(i64::from(read_u32(bytes, &mut cursor)?)),
            TYPE_UINT64 => Value::Int(read_u64(bytes, &mut cursor)? as i64),
            TYPE_INT16 => Value::Int(i64::from(read_i16(bytes, &mut cursor)?)),
            other => anyhow::bail!("未知的 VDF 类型标记 0x{other:02x}"),
        };
        map.insert(key, value);
    }
    Ok((map, cursor))
}

fn take<'a>(bytes: &'a [u8], cursor: &mut usize, width: usize) -> Result<&'a [u8]> {
    ensure!(*cursor + width <= bytes.len(), "VDF 标量越界");
    let slice = &bytes[*cursor..*cursor + width];
    *cursor += width;
    Ok(slice)
}

fn read_i32(bytes: &[u8], cursor: &mut usize) -> Result<i32> {
    Ok(i32::from_le_bytes(take(bytes, cursor, 4)?.try_into().unwrap()))
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32> {
    Ok(u32::from_le_bytes(take(bytes, cursor, 4)?.try_into().unwrap()))
}

fn read_i16(bytes: &[u8], cursor: &mut usize) -> Result<i16> {
    Ok(i16::from_le_bytes(take(bytes, cursor, 2)?.try_into().unwrap()))
}

fn read_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64> {
    Ok(u64::from_le_bytes(take(bytes, cursor, 8)?.try_into().unwrap()))
}
