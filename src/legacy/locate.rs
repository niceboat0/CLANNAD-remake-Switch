//! Locate and validate the 256-byte Siglus mask inside the engine executable.
//!
//! The offset differs between releases, so the mask is identified by behaviour:
//! a candidate must decrypt `global.sav` into a well-formed LZSS stream whose
//! declared decompressed size matches what the decoder produces.

use super::lzss;
use anyhow::{bail, ensure, Result};
use std::path::Path;

/// A known offset is tried first because it costs nothing and covers the Steam
/// release this importer was validated against.
const HINTED_OFFSET: usize = 0x6d_b6b0;

/// Sanity bound for a decoded `global.sav`; the real size is 31,480 bytes.
const MAX_DECODED: usize = 8 * 1024 * 1024;
const MAX_ENGINE_BYTES: usize = 128 * 1024 * 1024;
const MAX_PROBE_BYTES: usize = MAX_DECODED + MAX_DECODED / 8 + 32;

/// Mask candidates must start on a 4-byte boundary inside the executable.
const ALIGN: usize = 4;

pub fn mask(exe: &Path) -> Result<[u8; 256]> {
    let probe = probe_bytes(exe)?;
    mask_for_probe(exe, &probe)
}

pub(crate) fn mask_for_save(exe: &Path, global: &Path) -> Result<[u8; 256]> {
    let probe = lzss::read_file(global, MAX_PROBE_BYTES)?;
    mask_for_probe(exe, &probe)
}

fn mask_for_probe(exe: &Path, probe: &[u8]) -> Result<[u8; 256]> {
    let bytes = lzss::read_file(exe, MAX_ENGINE_BYTES)?;
    ensure!(bytes.len() > 256, "引擎可执行文件过小，无法包含掩码表");
    let payload = probe
        .get(12..)
        .filter(|payload| payload.len() >= 8)
        .ok_or_else(|| anyhow::anyhow!("global.sav 的压缩头被截断"))?;
    // The first decoded word must equal the exact payload length. Reject most
    // executable offsets with four XORs before copying or testing a whole mask.
    let expected = (payload.len() as u32).to_le_bytes();
    let prefix: [u8; 4] = std::array::from_fn(|i| payload[i] ^ expected[i]);
    for offset in std::iter::once(HINTED_OFFSET)
        .chain((0..=bytes.len().saturating_sub(256)).step_by(ALIGN))
        .filter(|&offset| offset + 256 <= bytes.len())
    {
        if bytes[offset..offset + 4] != prefix {
            continue;
        }
        let mut candidate = [0u8; 256];
        candidate.copy_from_slice(&bytes[offset..offset + 256]);
        if validates(&candidate, probe) {
            return Ok(candidate);
        }
    }
    bail!("未能确认存档掩码表：引擎版本不受支持或 global.sav 已损坏")
}

/// Read `global.sav` bytes to test mask candidates against.
fn probe_bytes(exe: &Path) -> Result<Vec<u8>> {
    let root = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("引擎路径没有父目录"))?;
    for name in super::SAVE_DIRS {
        let path = root.join(name).join("global.sav");
        if path.try_exists()? {
            return lzss::read_file(&path, MAX_PROBE_BYTES);
        }
    }
    bail!("定位掩码需要同目录下的 global.sav 作为校验样本")
}

/// True when `mask` turns the probe save into a well-formed LZSS stream.
///
/// Public so tests can synthesise an executable-shaped fixture.
pub fn validates(mask: &[u8; 256], probe: &[u8]) -> bool {
    // `global.sav` carries a 12-byte header before the masked payload.
    let Some(payload) = probe.get(12..) else {
        return false;
    };
    if payload.len() < 16 {
        return false;
    }
    if probe.len() > MAX_PROBE_BYTES {
        return false;
    }
    let header = lzss::unmask(&payload[..8], mask);
    let compressed = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
    let original = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    if compressed != payload.len() || original == 0 || original > MAX_DECODED {
        return false;
    }
    match lzss::container(probe, 12, mask, "global.sav") {
        Ok(decoded) => super::global::Global::parse(&decoded).is_ok(),
        Err(_) => false,
    }
}
