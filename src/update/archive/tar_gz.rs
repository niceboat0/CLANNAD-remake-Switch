//! Strict pure-Rust TAR.GZ unpacker (USTAR / PAX / GNU long names).
//! Rejects symlinks, hardlinks, device nodes, absolute paths, and traversal.
use crate::validate_safe_rel_path;
use anyhow::{Context, Result, bail, ensure};
use flate2::read::GzDecoder;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug)]
pub struct ExtractLimits {
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_single_file_bytes: u64,
}

impl Default for ExtractLimits {
    fn default() -> Self {
        Self {
            max_files: 65_536,
            max_total_bytes: 16 << 30,
            max_single_file_bytes: 8 << 30,
        }
    }
}

fn parse_tar_num(field: &[u8]) -> Result<u64> {
    if field.first().is_some_and(|&b| b & 0x80 != 0) {
        // GNU base-256 big-endian integer (positive only).
        ensure!(field[0] & 0x40 == 0, "不支持负数 TAR 数值字段");
        let mut val = (field[0] & 0x3f) as u64;
        for &b in &field[1..] {
            val = val
                .checked_shl(8)
                .context("TAR 数值字段溢出")?
                | (b as u64);
        }
        return Ok(val);
    }
    let trimmed = field
        .iter()
        .take_while(|&&b| b != 0)
        .copied()
        .collect::<Vec<_>>();
    let text = std::str::from_utf8(&trimmed)
        .context("TAR 数值字段编码无效")?
        .trim();
    if text.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(text, 8).context("TAR 八进制字段无效")
}

fn parse_cstr(field: &[u8]) -> Result<String> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    Ok(std::str::from_utf8(&field[..end])
        .context("TAR 路径包含无效 UTF-8")?
        .to_owned())
}

fn verify_header_checksum(block: &[u8; 512]) -> Result<()> {
    let expected = parse_tar_num(&block[148..156])?;
    let mut unsigned_sum: u64 = 0;
    for (i, &b) in block.iter().enumerate() {
        unsigned_sum += if (148..156).contains(&i) {
            b' ' as u64
        } else {
            b as u64
        };
    }
    ensure!(unsigned_sum == expected, "TAR 头部校验和失败");
    Ok(())
}

fn parse_pax_records(data: &[u8]) -> Result<(Option<String>, Option<u64>)> {
    let mut path = None;
    let mut size = None;
    let mut rest = data;
    while !rest.is_empty() {
        let Some(sp) = rest.iter().position(|&b| b == b' ') else {
            bail!("PAX 记录格式无效");
        };
        let len: usize = std::str::from_utf8(&rest[..sp])?.parse()?;
        ensure!(len > sp + 1 && len <= rest.len(), "PAX 记录长度无效");
        let record = &rest[sp + 1..len];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        if let Some(eq) = record.iter().position(|&b| b == b'=') {
            let key = &record[..eq];
            let val = std::str::from_utf8(&record[eq + 1..])?;
            if key == b"path" {
                path = Some(val.to_owned());
            } else if key == b"size" {
                size = Some(val.parse()?);
            }
        }
        rest = &rest[len..];
    }
    Ok((path, size))
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    let mut read = 0;
    while read < buf.len() {
        match reader.read(&mut buf[read..]) {
            Ok(0) if read == 0 => return Ok(false),
            Ok(0) => bail!("TAR 归档意外截断"),
            Ok(n) => read += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(true)
}

fn discard_exact(reader: &mut impl Read, mut count: u64) -> Result<()> {
    let mut buf = [0u8; 4096];
    while count > 0 {
        let take = (count as usize).min(buf.len());
        reader.read_exact(&mut buf[..take])?;
        count -= take as u64;
    }
    Ok(())
}

pub fn unpack_tar_gz(
    archive_path: &Path,
    dest_dir: &Path,
    limits: ExtractLimits,
    mut on_progress: impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    let file = File::open(archive_path).context("无法打开 TAR.GZ 文件")?;
    let mut gz = GzDecoder::new(io::BufReader::new(file));
    unpack_tar(&mut gz, dest_dir, limits, &mut on_progress)
}

pub fn unpack_tar(
    reader: &mut impl Read,
    dest_dir: &Path,
    limits: ExtractLimits,
    on_progress: &mut impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(dest_dir)?;
    let canonical_root = dest_dir.canonicalize()?;
    let mut extracted = Vec::new();
    let mut total_bytes = 0u64;
    let mut pending_gnu_name: Option<String> = None;
    let mut pending_pax_path: Option<String> = None;
    let mut pending_pax_size: Option<u64> = None;
    let mut buf = vec![0u8; 64 * 1024];

    loop {
        let mut header = [0u8; 512];
        if !read_exact_or_eof(reader, &mut header)? {
            break;
        }
        if header.iter().all(|&b| b == 0) {
            // End-of-archive zero block(s).
            break;
        }
        verify_header_checksum(&header)?;
        let typeflag = header[156];
        let raw_size = parse_tar_num(&header[124..136])?;
        let mode = parse_tar_num(&header[100..108])? as u32;
        let pad = (512 - (raw_size % 512)) % 512;

        match typeflag {
            b'L' => {
                ensure!(raw_size <= 64 * 1024, "GNU 长文件名过长");
                let mut data = vec![0u8; raw_size as usize];
                reader.read_exact(&mut data)?;
                discard_exact(reader, pad)?;
                pending_gnu_name = Some(parse_cstr(&data)?);
                continue;
            }
            b'x' => {
                ensure!(raw_size <= 64 * 1024, "PAX 扩展头过大");
                let mut data = vec![0u8; raw_size as usize];
                reader.read_exact(&mut data)?;
                discard_exact(reader, pad)?;
                let (p, s) = parse_pax_records(&data)?;
                pending_pax_path = p;
                pending_pax_size = s;
                continue;
            }
            b'g' => {
                // Global PAX header: discard safely.
                ensure!(raw_size <= 64 * 1024, "全局 PAX 头过大");
                discard_exact(reader, raw_size + pad)?;
                continue;
            }
            b'0' | 0 | b'5' => {}
            _ => bail!("TAR 归档包含不支持或危险的条目类型：0x{typeflag:02x}"),
        }

        let size = pending_pax_size.take().unwrap_or(raw_size);
        let entry_pad = (512 - (size % 512)) % 512;
        let name = if let Some(p) = pending_pax_path.take() {
            pending_gnu_name = None;
            p
        } else if let Some(g) = pending_gnu_name.take() {
            g
        } else {
            let name_part = parse_cstr(&header[0..100])?;
            let prefix = parse_cstr(&header[345..500])?;
            if prefix.is_empty() {
                name_part
            } else {
                format!("{prefix}/{name_part}")
            }
        };

        let trimmed = name
            .strip_prefix("./")
            .unwrap_or(&name)
            .trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "." {
            ensure!(typeflag == b'5' && size == 0, "TAR 根目录条目无效");
            continue;
        }
        let rel = validate_safe_rel_path(trimmed)?;
        let out_path = canonical_root.join(&rel);
        ensure!(out_path.starts_with(&canonical_root), "拒绝越界写入");

        if typeflag == b'5' {
            ensure!(size == 0, "TAR 目录条目长度非零");
            fs::create_dir_all(&out_path)?;
            continue;
        }

        ensure!(extracted.len() < limits.max_files, "TAR 文件数量超出上限");
        ensure!(size <= limits.max_single_file_bytes, "TAR 单文件超出上限");
        total_bytes = total_bytes
            .checked_add(size)
            .filter(|&t| t <= limits.max_total_bytes)
            .context("TAR 解压总大小超出上限")?;

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&out_path)?;
        let mut remaining = size;
        while remaining > 0 {
            let take = (remaining as usize).min(buf.len());
            reader.read_exact(&mut buf[..take])?;
            out.write_all(&buf[..take])?;
            remaining -= take as u64;
        }
        out.sync_all()?;
        drop(out);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perm = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
            fs::set_permissions(&out_path, fs::Permissions::from_mode(perm))?;
        }
        #[cfg(not(unix))]
        let _ = mode;

        discard_exact(reader, entry_pad)?;
        extracted.push(rel);
        on_progress(total_bytes);
    }

    Ok(extracted)
}
