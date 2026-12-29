//! Pure-Rust 7z single-file and multi-volume (.7z.001..N) reader & unpacker.
//! Supports Copy (-mx=0), LZMA1, LZMA2, x86 BCJ, raw headers, and encoded headers.
use super::lzma;
use super::tar_gz::ExtractLimits;
use crate::validate_safe_rel_path;
use anyhow::{Context, Result, bail, ensure};
use crc32fast::Hasher as Crc32;
use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

const SIGNATURE: &[u8; 6] = b"7z\xbc\xaf\x27\x1c";
const K_END: u8 = 0x00;
const K_HEADER: u8 = 0x01;
const K_MAIN_STREAMS_INFO: u8 = 0x04;
const K_FILES_INFO: u8 = 0x05;
const K_PACK_INFO: u8 = 0x06;
const K_UNPACK_INFO: u8 = 0x07;
const K_SUB_STREAMS_INFO: u8 = 0x08;
const K_SIZE: u8 = 0x09;
const K_CRC: u8 = 0x0A;
const K_FOLDER: u8 = 0x0B;
const K_CODERS_UNPACK_SIZE: u8 = 0x0C;
const K_NUM_UNPACK_STREAM: u8 = 0x0D;
const K_EMPTY_STREAM: u8 = 0x0E;
const K_EMPTY_FILE: u8 = 0x0F;
const K_ANTI: u8 = 0x10;
const K_NAME: u8 = 0x11;
const K_ENCODED_HEADER: u8 = 0x17;

/// Read + Seek view concatenated over sorted volume files without duplicating bytes on disk.
pub struct MultiVolumeReader {
    files: Vec<(File, u64)>,
    total_len: u64,
    pos: u64,
}

impl MultiVolumeReader {
    pub fn open(volumes: &[PathBuf]) -> Result<Self> {
        ensure!(!volumes.is_empty(), "分卷列表不能为空");
        let mut files = Vec::with_capacity(volumes.len());
        let mut total_len = 0u64;
        for path in volumes {
            let file = File::open(path)
                .with_context(|| format!("无法打开分卷文件 {}", path.display()))?;
            let len = file.metadata()?.len();
            ensure!(len > 0, "分卷文件为空：{}", path.display());
            total_len = total_len.checked_add(len).context("分卷总大小溢出")?;
            files.push((file, len));
        }
        Ok(Self {
            files,
            total_len,
            pos: 0,
        })
    }

    fn locate(&self, offset: u64) -> Option<(usize, u64)> {
        let mut acc = 0u64;
        for (i, (_, len)) in self.files.iter().enumerate() {
            if offset < acc + *len {
                return Some((i, offset - acc));
            }
            acc += *len;
        }
        None
    }
}

impl Read for MultiVolumeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.total_len || buf.is_empty() {
            return Ok(0);
        }
        let Some((idx, inner_off)) = self.locate(self.pos) else {
            return Ok(0);
        };
        let (file, len) = &mut self.files[idx];
        file.seek(SeekFrom::Start(inner_off))?;
        let avail = (*len - inner_off).min(buf.len() as u64) as usize;
        let n = file.read(&mut buf[..avail])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for MultiVolumeReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(d) => self.total_len as i128 + d as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before start",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

fn read_u8(r: &mut impl Read) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u32_le(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64_7z(r: &mut impl Read) -> Result<u64> {
    let first = read_u8(r)?;
    let mut mask = 0x80u8;
    let mut value = 0u64;
    for i in 0..8 {
        if first & mask == 0 {
            let high = (first & (mask - 1)) as u64;
            return Ok(value | (high << (8 * i)));
        }
        let next = read_u8(r)? as u64;
        value |= next << (8 * i);
        mask >>= 1;
    }
    Ok(value)
}

fn read_bool_vector(r: &mut impl Read, count: usize) -> Result<Vec<bool>> {
    let mut out = Vec::with_capacity(count);
    let mut byte = 0u8;
    let mut mask = 0u8;
    for _ in 0..count {
        if mask == 0 {
            byte = read_u8(r)?;
            mask = 0x80;
        }
        out.push(byte & mask != 0);
        mask >>= 1;
    }
    Ok(out)
}

fn read_all_or_bool_vector(r: &mut impl Read, count: usize) -> Result<Vec<bool>> {
    let all = read_u8(r)?;
    if all != 0 {
        Ok(vec![true; count])
    } else {
        read_bool_vector(r, count)
    }
}

fn read_digests(r: &mut impl Read, count: usize) -> Result<Vec<Option<u32>>> {
    let defined = read_all_or_bool_vector(r, count)?;
    let mut out = Vec::with_capacity(count);
    for is_def in defined {
        if is_def {
            out.push(Some(read_u32_le(r)?));
        } else {
            out.push(None);
        }
    }
    Ok(out)
}

#[derive(Clone, Debug)]
struct Coder {
    codec_id: Vec<u8>,
    props: Vec<u8>,
}

#[derive(Clone, Debug)]
struct Folder {
    coders: Vec<Coder>,
    unpack_sizes: Vec<u64>,
    crc: Option<u32>,
}

#[derive(Default, Debug)]
struct StreamsInfo {
    pack_pos: u64,
    pack_sizes: Vec<u64>,
    folders: Vec<Folder>,
    sub_stream_counts: Vec<usize>,
    sub_stream_sizes: Vec<u64>,
    sub_stream_crcs: Vec<Option<u32>>,
}

fn parse_streams_info(r: &mut impl Read) -> Result<StreamsInfo> {
    let mut info = StreamsInfo::default();
    let mut nid = read_u8(r)?;
    if nid == K_PACK_INFO {
        info.pack_pos = read_u64_7z(r)?;
        let num_pack = read_u64_7z(r)? as usize;
        ensure!(num_pack <= 4096, "7z 打包流数量超限");
        loop {
            let sub = read_u8(r)?;
            match sub {
                K_END => break,
                K_SIZE => {
                    info.pack_sizes = (0..num_pack)
                        .map(|_| read_u64_7z(r))
                        .collect::<Result<Vec<_>>>()?;
                }
                K_CRC => {
                    let _ = read_digests(r, num_pack)?;
                }
                _ => bail!("7z PackInfo 包含未知字段 0x{sub:02x}"),
            }
        }
        nid = read_u8(r)?;
    }

    if nid == K_UNPACK_INFO {
        let mut sub = read_u8(r)?;
        ensure!(sub == K_FOLDER, "7z UnpackInfo 缺少 Folder");
        let num_folders = read_u64_7z(r)? as usize;
        ensure!(num_folders <= 4096, "7z Folder 数量超限");
        let external = read_u8(r)?;
        ensure!(external == 0, "不支持外部 7z Folder 流");

        for _ in 0..num_folders {
            let num_coders = read_u64_7z(r)? as usize;
            ensure!((1..=4).contains(&num_coders), "7z 编码器链长度不支持");
            let mut coders = Vec::with_capacity(num_coders);
            let mut total_in = 0usize;
            let mut total_out = 0usize;
            for _ in 0..num_coders {
                let flags = read_u8(r)?;
                let id_size = (flags & 0x0F) as usize;
                let is_complex = flags & 0x10 != 0;
                let has_attrs = flags & 0x20 != 0;
                ensure!(flags & 0x80 == 0, "不支持 7z 扩展编码器标志");
                let mut codec_id = vec![0u8; id_size];
                r.read_exact(&mut codec_id)?;
                let (in_streams, out_streams) = if is_complex {
                    (read_u64_7z(r)? as usize, read_u64_7z(r)? as usize)
                } else {
                    (1, 1)
                };
                ensure!(
                    in_streams == 1 && out_streams == 1,
                    "不支持多输入/多输出 7z 编码器"
                );
                total_in += in_streams;
                total_out += out_streams;
                let props = if has_attrs {
                    let plen = read_u64_7z(r)? as usize;
                    ensure!(plen <= 64, "7z 编码器属性过长");
                    let mut p = vec![0u8; plen];
                    r.read_exact(&mut p)?;
                    p
                } else {
                    Vec::new()
                };
                coders.push(Coder { codec_id, props });
            }
            for _ in 0..total_out.saturating_sub(1) {
                let _in_idx = read_u64_7z(r)?;
                let _out_idx = read_u64_7z(r)?;
            }
            let packed_count = total_in.saturating_sub(total_out.saturating_sub(1));
            if packed_count > 1 {
                for _ in 0..packed_count {
                    let _ = read_u64_7z(r)?;
                }
            }
            info.folders.push(Folder {
                coders,
                unpack_sizes: Vec::new(),
                crc: None,
            });
        }

        sub = read_u8(r)?;
        ensure!(sub == K_CODERS_UNPACK_SIZE, "7z 缺少 CodersUnpackSize");
        for folder in &mut info.folders {
            for _ in 0..folder.coders.len() {
                folder.unpack_sizes.push(read_u64_7z(r)?);
            }
        }
        loop {
            sub = read_u8(r)?;
            match sub {
                K_END => break,
                K_CRC => {
                    let crcs = read_digests(r, info.folders.len())?;
                    for (folder, crc) in info.folders.iter_mut().zip(crcs) {
                        folder.crc = crc;
                    }
                }
                _ => bail!("7z UnpackInfo 未知字段 0x{sub:02x}"),
            }
        }
        nid = read_u8(r)?;
    }

    if nid == K_SUB_STREAMS_INFO {
        info.sub_stream_counts = vec![1; info.folders.len()];
        let mut sizes_read = false;
        let mut crcs_read = false;
        loop {
            let sub = read_u8(r)?;
            match sub {
                K_END => break,
                K_NUM_UNPACK_STREAM => {
                    for count in &mut info.sub_stream_counts {
                        *count = read_u64_7z(r)? as usize;
                    }
                }
                K_SIZE => {
                    sizes_read = true;
                    for (folder, &count) in info.folders.iter().zip(&info.sub_stream_counts) {
                        if count == 0 {
                            continue;
                        }
                        let folder_total = *folder.unpack_sizes.last().unwrap_or(&0);
                        let mut sum = 0u64;
                        for _ in 0..count - 1 {
                            let s = read_u64_7z(r)?;
                            sum = sum.checked_add(s).context("7z 子流大小溢出")?;
                            info.sub_stream_sizes.push(s);
                        }
                        ensure!(sum <= folder_total, "7z 子流总大小超过 Folder 大小");
                        info.sub_stream_sizes.push(folder_total - sum);
                    }
                }
                K_CRC => {
                    crcs_read = true;
                    let need_crc: usize = info
                        .folders
                        .iter()
                        .zip(&info.sub_stream_counts)
                        .map(|(f, &c)| if c == 1 && f.crc.is_some() { 0 } else { c })
                        .sum();
                    let raw = read_digests(r, need_crc)?;
                    let mut iter = raw.into_iter();
                    for (f, &c) in info.folders.iter().zip(&info.sub_stream_counts) {
                        if c == 1 && f.crc.is_some() {
                            info.sub_stream_crcs.push(f.crc);
                        } else {
                            for _ in 0..c {
                                info.sub_stream_crcs.push(iter.next().flatten());
                            }
                        }
                    }
                }
                _ => bail!("7z SubStreamsInfo 未知字段 0x{sub:02x}"),
            }
        }
        if !sizes_read {
            for (folder, &count) in info.folders.iter().zip(&info.sub_stream_counts) {
                if count == 1 {
                    info.sub_stream_sizes
                        .push(*folder.unpack_sizes.last().unwrap_or(&0));
                }
            }
        }
        if !crcs_read {
            for (folder, &count) in info.folders.iter().zip(&info.sub_stream_counts) {
                if count == 1 {
                    info.sub_stream_crcs.push(folder.crc);
                } else {
                    info.sub_stream_crcs.extend(std::iter::repeat_n(None, count));
                }
            }
        }
        nid = read_u8(r)?;
    } else {
        for folder in &info.folders {
            info.sub_stream_counts.push(1);
            info.sub_stream_sizes
                .push(*folder.unpack_sizes.last().unwrap_or(&0));
            info.sub_stream_crcs.push(folder.crc);
        }
    }

    ensure!(nid == K_END, "7z StreamsInfo 缺少结束标志");
    Ok(info)
}

#[derive(Debug)]
struct FileEntry {
    name: String,
    is_dir: bool,
    has_stream: bool,
    size: u64,
    crc: Option<u32>,
}

fn parse_files_info(r: &mut impl Read, streams: &StreamsInfo) -> Result<Vec<FileEntry>> {
    let num_files = read_u64_7z(r)? as usize;
    ensure!(num_files <= 65_536, "7z 文件数量超限");
    let mut empty_streams = vec![false; num_files];
    let mut empty_files: Vec<bool> = Vec::new();
    let mut names: Vec<String> = Vec::new();

    loop {
        let prop = read_u8(r)?;
        if prop == K_END {
            break;
        }
        let prop_size = read_u64_7z(r)? as usize;
        ensure!(prop_size <= 16 * 1024 * 1024, "7z 文件属性块过大");
        let mut body = vec![0u8; prop_size];
        r.read_exact(&mut body)?;
        let mut cur = Cursor::new(&body);
        match prop {
            K_EMPTY_STREAM => {
                empty_streams = read_bool_vector(&mut cur, num_files)?;
            }
            K_EMPTY_FILE => {
                let count = empty_streams.iter().filter(|&&b| b).count();
                empty_files = read_bool_vector(&mut cur, count)?;
            }
            K_ANTI => {
                bail!("7z 归档包含不支持的反删除项");
            }
            K_NAME => {
                let external = read_u8(&mut cur)?;
                ensure!(external == 0, "不支持外部 7z 文件名流");
                let utf16_bytes = &body[1..];
                ensure!(utf16_bytes.len() % 2 == 0, "7z UTF-16 文件名对齐错误");
                let mut current = Vec::new();
                for pair in utf16_bytes.chunks_exact(2) {
                    let ch = u16::from_le_bytes([pair[0], pair[1]]);
                    if ch == 0 {
                        names.push(String::from_utf16(&current).context("7z 文件名编码无效")?);
                        current.clear();
                    } else {
                        current.push(ch);
                    }
                }
                ensure!(names.len() == num_files, "7z 文件名数量与条目不符");
            }
            // Timestamps, attributes, start pos, dummy padding are safely skipped.
            _ => {}
        }
    }

    ensure!(names.len() == num_files, "7z 缺少文件名表");
    let mut stream_idx = 0usize;
    let mut empty_idx = 0usize;
    let mut entries = Vec::with_capacity(num_files);
    for (i, name) in names.into_iter().enumerate() {
        if empty_streams[i] {
            let is_empty_file = empty_files.get(empty_idx).copied().unwrap_or(false);
            empty_idx += 1;
            entries.push(FileEntry {
                name,
                is_dir: !is_empty_file,
                has_stream: false,
                size: 0,
                crc: None,
            });
        } else {
            let size = *streams
                .sub_stream_sizes
                .get(stream_idx)
                .context("7z 缺少文件流长度")?;
            let crc = streams.sub_stream_crcs.get(stream_idx).copied().flatten();
            stream_idx += 1;
            entries.push(FileEntry {
                name,
                is_dir: false,
                has_stream: true,
                size,
                crc,
            });
        }
    }
    Ok(entries)
}

fn decode_folder_stream<R: Read + Seek, W: Write>(
    reader: &mut R,
    pack_offset: u64,
    pack_size: u64,
    folder: &Folder,
    out: &mut W,
) -> Result<()> {
    reader.seek(SeekFrom::Start(32 + pack_offset))?;
    let unpacked_size = *folder
        .unpack_sizes
        .last()
        .context("7z Folder 缺少解压长度")?;

    // Fast streaming path for single Copy coder (used by release.py `-t7z -mx=0` multi-volume splits!).
    if folder.coders.len() == 1 && folder.coders[0].codec_id == [0x00] {
        ensure!(pack_size == unpacked_size, "7z Copy 编码长度不符");
        let mut remaining = pack_size;
        let mut buf = vec![0u8; 256 * 1024];
        while remaining > 0 {
            let take = (remaining as usize).min(buf.len());
            reader.read_exact(&mut buf[..take])?;
            out.write_all(&buf[..take])?;
            remaining -= take as u64;
        }
        return Ok(());
    }

    // Single LZMA1 or LZMA2 streaming path.
    if folder.coders.len() == 1 {
        let coder = &folder.coders[0];
        let mut limited = reader.take(pack_size);
        match coder.codec_id.as_slice() {
            [0x03, 0x01, 0x01] => {
                lzma::decode_lzma1(&coder.props, &mut limited, out, unpacked_size)?;
                return Ok(());
            }
            [0x21] => {
                lzma::decode_lzma2(&coder.props, &mut limited, out, unpacked_size)?;
                return Ok(());
            }
            _ => bail!("不支持的 7z 压缩算法：{:?}", coder.codec_id),
        }
    }

    // Two-coder chain: BCJ x86 + LZMA1/LZMA2 (common for executables).
    if folder.coders.len() == 2 {
        let bcj = folder
            .coders
            .iter()
            .find(|c| c.codec_id == [0x03, 0x03, 0x01, 0x03]);
        let comp = folder
            .coders
            .iter()
            .find(|c| c.codec_id == [0x21] || c.codec_id == [0x03, 0x01, 0x01]);
        if let (Some(_), Some(c)) = (bcj, comp) {
            ensure!(unpacked_size <= 512 * 1024 * 1024, "BCJ 缓冲超出安全上限");
            let mut buf = Vec::with_capacity(unpacked_size as usize);
            let mut limited = reader.take(pack_size);
            if c.codec_id == [0x21] {
                lzma::decode_lzma2(&c.props, &mut limited, &mut buf, unpacked_size)?;
            } else {
                lzma::decode_lzma1(&c.props, &mut limited, &mut buf, unpacked_size)?;
            }
            lzma::bcj_x86_decode(&mut buf);
            out.write_all(&buf)?;
            return Ok(());
        }
    }

    bail!("不支持的 7z 编码器组合：{:?}", folder.coders);
}

fn read_header_bytes<R: Read + Seek>(reader: &mut R) -> Result<Vec<u8>> {
    reader.seek(SeekFrom::Start(0))?;
    let mut sig_hdr = [0u8; 32];
    reader.read_exact(&mut sig_hdr).context("7z 文件头不完整")?;
    ensure!(&sig_hdr[0..6] == SIGNATURE, "不是有效的 7z 归档");
    let start_crc = u32::from_le_bytes(sig_hdr[8..12].try_into()?);
    let mut crc = Crc32::new();
    crc.update(&sig_hdr[12..32]);
    ensure!(crc.finalize() == start_crc, "7z 起始头 CRC 校验失败");

    let next_offset = u64::from_le_bytes(sig_hdr[12..20].try_into()?);
    let next_size = u64::from_le_bytes(sig_hdr[20..28].try_into()?);
    let next_crc = u32::from_le_bytes(sig_hdr[28..32].try_into()?);
    ensure!(next_size <= 32 * 1024 * 1024, "7z 头部元数据过大");

    reader.seek(SeekFrom::Start(
        32u64.checked_add(next_offset).context("7z 头部偏移溢出")?,
    ))?;
    let mut next_header = vec![0u8; next_size as usize];
    reader.read_exact(&mut next_header)?;
    let mut hcrc = Crc32::new();
    hcrc.update(&next_header);
    ensure!(hcrc.finalize() == next_crc, "7z 元数据 CRC 校验失败");

    if next_header.first() == Some(&K_HEADER) {
        return Ok(next_header);
    }
    ensure!(
        next_header.first() == Some(&K_ENCODED_HEADER),
        "不支持的 7z 头部类型"
    );
    let mut cur = Cursor::new(&next_header[1..]);
    let enc = parse_streams_info(&mut cur)?;
    ensure!(
        enc.folders.len() == 1 && enc.pack_sizes.len() == 1,
        "不支持多段编码 7z 头部"
    );
    let mut decoded = Vec::new();
    decode_folder_stream(
        reader,
        enc.pack_pos,
        enc.pack_sizes[0],
        &enc.folders[0],
        &mut decoded,
    )?;
    if let Some(expected_crc) = enc.folders[0].crc {
        let mut c = Crc32::new();
        c.update(&decoded);
        ensure!(c.finalize() == expected_crc, "7z 编码头部 CRC 校验失败");
    }
    ensure!(decoded.first() == Some(&K_HEADER), "7z 解码头部无效");
    Ok(decoded)
}

fn parse_archive_metadata<R: Read + Seek>(
    reader: &mut R,
) -> Result<(StreamsInfo, Vec<FileEntry>)> {
    let header = read_header_bytes(reader)?;
    let mut cur = Cursor::new(&header[1..]);
    let mut streams = StreamsInfo::default();
    let mut files = Vec::new();
    loop {
        let nid = read_u8(&mut cur)?;
        match nid {
            K_END => break,
            K_MAIN_STREAMS_INFO => streams = parse_streams_info(&mut cur)?,
            K_FILES_INFO => files = parse_files_info(&mut cur, &streams)?,
            _ => bail!("7z 头部包含不支持的段 0x{nid:02x}"),
        }
    }
    Ok((streams, files))
}

/// Streams a folder's unpacked bytes sequentially into multiple file sinks, verifying CRCs.
struct MultiFileSink<'a> {
    root: &'a Path,
    targets: Vec<(PathBuf, u64, Option<u32>)>,
    index: usize,
    current_file: Option<File>,
    current_crc: Crc32,
    current_written: u64,
    total_written: u64,
    on_progress: &'a mut dyn FnMut(u64),
}

impl<'a> MultiFileSink<'a> {
    fn open_current(&mut self) -> io::Result<()> {
        while self.index < self.targets.len() && self.targets[self.index].1 == 0 {
            let path = self.root.join(&self.targets[self.index].0);
            if let Some(p) = path.parent() {
                fs::create_dir_all(p)?;
            }
            File::create(&path)?;
            self.index += 1;
        }
        if self.index < self.targets.len() && self.current_file.is_none() {
            let path = self.root.join(&self.targets[self.index].0);
            if let Some(p) = path.parent() {
                fs::create_dir_all(p)?;
            }
            self.current_file = Some(File::create(&path)?);
            self.current_crc = Crc32::new();
            self.current_written = 0;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        self.open_current()?;
        ensure!(
            self.index == self.targets.len() && self.current_file.is_none(),
            "7z 解压流长度不足"
        );
        Ok(())
    }
}

impl Write for MultiFileSink<'_> {
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let orig_len = buf.len();
        while !buf.is_empty() {
            self.open_current()?;
            if self.index >= self.targets.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "7z 解压流超出预期长度",
                ));
            }
            let expected_size = self.targets[self.index].1;
            let remain = (expected_size - self.current_written) as usize;
            let take = remain.min(buf.len());
            if let Some(f) = &mut self.current_file {
                f.write_all(&buf[..take])?;
            }
            self.current_crc.update(&buf[..take]);
            self.current_written += take as u64;
            self.total_written += take as u64;
            buf = &buf[take..];

            if self.current_written == expected_size {
                if let Some(f) = self.current_file.take() {
                    f.sync_all()?;
                }
                let actual_crc = std::mem::replace(&mut self.current_crc, Crc32::new()).finalize();
                if let Some(expected_crc) = self.targets[self.index].2
                    && actual_crc != expected_crc
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "7z 文件 CRC32 校验失败",
                    ));
                }
                self.index += 1;
                (self.on_progress)(self.total_written);
            }
        }
        Ok(orig_len)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(f) = &mut self.current_file {
            f.flush()?;
        }
        Ok(())
    }
}

pub fn unpack_7z_reader<R: Read + Seek>(
    reader: &mut R,
    dest_dir: &Path,
    limits: ExtractLimits,
    mut on_progress: impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    let (streams, entries) = parse_archive_metadata(reader)?;
    ensure!(entries.len() <= limits.max_files, "7z 文件数量超出上限");
    fs::create_dir_all(dest_dir)?;
    let canonical_root = dest_dir.canonicalize()?;

    let mut total_bytes = 0u64;
    let mut extracted = Vec::new();
    let mut streamed_targets = Vec::new();
    for entry in &entries {
        let rel = validate_safe_rel_path(&entry.name)?;
        let out_path = canonical_root.join(&rel);
        ensure!(out_path.starts_with(&canonical_root), "拒绝越界写入");
        if entry.is_dir {
            fs::create_dir_all(&out_path)?;
        } else if !entry.has_stream {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            File::create(&out_path)?;
            extracted.push(rel);
        } else {
            ensure!(
                entry.size <= limits.max_single_file_bytes,
                "7z 单文件超出上限"
            );
            total_bytes = total_bytes
                .checked_add(entry.size)
                .filter(|&t| t <= limits.max_total_bytes)
                .context("7z 解压总大小超出上限")?;
            streamed_targets.push((rel.clone(), entry.size, entry.crc));
            extracted.push(rel);
        }
    }

    let mut target_cursor = 0usize;
    let mut pack_offset = streams.pack_pos;
    let mut written_so_far = 0u64;
    for (folder_idx, folder) in streams.folders.iter().enumerate() {
        let pack_size = *streams
            .pack_sizes
            .get(folder_idx)
            .context("7z 缺少打包流大小")?;
        let count = *streams.sub_stream_counts.get(folder_idx).unwrap_or(&1);
        let slice_end = target_cursor + count;
        ensure!(
            slice_end <= streamed_targets.len(),
            "7z 子流与文件条目数量不匹配"
        );
        let folder_targets = streamed_targets[target_cursor..slice_end].to_vec();
        target_cursor = slice_end;

        let mut progress_cb = |n: u64| on_progress(written_so_far + n);
        let mut sink = MultiFileSink {
            root: &canonical_root,
            targets: folder_targets,
            index: 0,
            current_file: None,
            current_crc: Crc32::new(),
            current_written: 0,
            total_written: 0,
            on_progress: &mut progress_cb,
        };
        decode_folder_stream(reader, pack_offset, pack_size, folder, &mut sink)?;
        let delta = sink.total_written;
        sink.finish()?;
        written_so_far += delta;
        pack_offset += pack_size;
    }
    ensure!(
        target_cursor == streamed_targets.len(),
        "7z 存在未解压的文件流"
    );

    Ok(extracted)
}

pub fn unpack_single(
    path: &Path,
    dest_dir: &Path,
    limits: ExtractLimits,
    on_progress: impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    let mut file = File::open(path).context("无法打开 7z 文件")?;
    unpack_7z_reader(&mut file, dest_dir, limits, on_progress)
}

pub fn unpack_volumes(
    volumes: &[PathBuf],
    dest_dir: &Path,
    limits: ExtractLimits,
    on_progress: impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    let mut reader = MultiVolumeReader::open(volumes)?;
    unpack_7z_reader(&mut reader, dest_dir, limits, on_progress)
}
