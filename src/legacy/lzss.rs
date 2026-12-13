//! Siglus LZSS container decoding.
//!
//! Every payload is masked with the engine's 256-byte table and then a header of
//! `(compressed_size, original_size)` precedes an LZSS stream whose flag byte is
//! read least-significant bit first.

use anyhow::{ensure, Context, Result};
use std::io::Read;
use std::path::Path;

/// Generous bounds for supported saves (observed slot payloads are below 1 MiB).
pub const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENCODED_BYTES: usize = MAX_DECODED_BYTES + MAX_DECODED_BYTES / 8 + 16;

pub(crate) fn read_file(path: &Path, maximum: usize) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).with_context(|| format!("无法读取 {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("无法读取 {}", path.display()))?;
    ensure!(
        bytes.len() <= maximum,
        "{} 超出支持的文件大小上限",
        path.display()
    );
    Ok(bytes)
}

pub(crate) fn read(path: &Path, offset: usize, mask: &[u8; 256], name: &str) -> Result<Vec<u8>> {
    let maximum = offset
        .checked_add(MAX_ENCODED_BYTES)
        .context("存档偏移无效")?;
    let bytes = read_file(path, maximum)?;
    container(&bytes, offset, mask, name)
}

/// XOR `bytes` with the 256-byte table, wrapping every 256 bytes.
pub fn unmask(bytes: &[u8], mask: &[u8; 256]) -> Vec<u8> {
    bytes
        .iter()
        .enumerate()
        .map(|(i, &b)| b ^ mask[i % 256])
        .collect()
}

/// Decode a Siglus LZSS stream, returning at most `expected` bytes.
///
/// A zero back-reference distance terminates the stream after the declared output.
pub fn decompress(bytes: &[u8], expected: usize) -> Result<Vec<u8>> {
    ensure!(expected <= MAX_DECODED_BYTES, "解压大小超出支持的上限");
    let mut out = Vec::with_capacity(expected.min(1 << 20));
    let mut i = 0usize;
    while i < bytes.len() && out.len() < expected {
        let flags = bytes[i];
        i += 1;
        for bit in 0..8 {
            if i >= bytes.len() || out.len() >= expected {
                break;
            }
            if flags >> bit & 1 == 1 {
                out.push(bytes[i]);
                i += 1;
                continue;
            }
            ensure!(i + 1 < bytes.len(), "LZSS 回溯标记被截断");
            let word = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
            i += 2;
            let distance = usize::from(word >> 4);
            let length = usize::from(word & 0xF) + 2;
            if distance == 0 {
                ensure!(out.len() == expected, "LZSS 数据提前结束");
                return Ok(out);
            }
            ensure!(
                distance <= out.len(),
                "LZSS 回溯距离越界（{distance} > {}）",
                out.len()
            );
            ensure!(
                length <= expected - out.len(),
                "LZSS 回溯超出声明的解压长度"
            );
            let start = out.len() - distance;
            for k in 0..length {
                let byte = out[start + k];
                out.push(byte);
            }
        }
    }
    ensure!(out.len() == expected, "LZSS 数据被截断，解压长度不足");
    Ok(out)
}

/// A masked Siglus container: read the header, then the LZSS payload.
///
/// `offset` is where the masked payload starts inside the file.
pub fn container(bytes: &[u8], offset: usize, mask: &[u8; 256], name: &str) -> Result<Vec<u8>> {
    let payload = bytes
        .get(offset..)
        .context(format!("{name} 的载荷偏移超出文件长度"))?;
    ensure!(payload.len() >= 8, "{name} 的载荷过短");
    ensure!(
        payload.len() <= MAX_ENCODED_BYTES,
        "{name} 的压缩载荷超出上限"
    );
    let header = unmask(&payload[..8], mask);
    let compressed = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
    let original = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    ensure!(compressed > 8 && original > 0, "{name} 的压缩头无效");
    ensure!(
        compressed == payload.len(),
        "{name} 的压缩长度不符：声明 {compressed}，实际 {}",
        payload.len()
    );
    ensure!(original <= MAX_DECODED_BYTES, "{name} 的解压大小超出上限");
    let masked = unmask(payload, mask);
    let decoded = decompress(&masked[8..], original)?;
    ensure!(
        decoded.len() == original,
        "{name} 解压长度不符：期望 {original}，实际 {}",
        decoded.len()
    );
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    #[test]
    fn oversized_files_are_rejected_by_the_bounded_reader() {
        let path = std::env::temp_dir().join(format!(
            "clannad-bounded-read-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, [0; 32]).unwrap();
        assert!(super::read_file(&path, 16).is_err());
        assert_eq!(super::read_file(&path, 32).unwrap().len(), 32);
        std::fs::remove_file(path).unwrap();
    }
}
