//! Format-driven archive verification and unpacking (ZIP, TAR.GZ, 7z single & multi-volume, Raw).
pub mod lzma;
pub mod sevenz;
pub mod tar_gz;

use crate::{
    manifest::{ArtifactFile, Packaging},
    sha256_file, validate_safe_rel_path,
};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub use tar_gz::ExtractLimits;
use zip::ZipArchive;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectedFormat {
    Zip,
    Gzip,
    Sevenz,
    Raw,
}

pub fn detect_magic(path: &Path) -> Result<DetectedFormat> {
    let mut file = File::open(path)?;
    let mut head = [0u8; 6];
    let n = file.read(&mut head)?;
    if n >= 6 && &head[..6] == b"7z\xbc\xaf\x27\x1c" {
        return Ok(DetectedFormat::Sevenz);
    }
    if n >= 4 && &head[..4] == b"PK\x03\x04" {
        return Ok(DetectedFormat::Zip);
    }
    if n >= 2 && &head[..2] == b"\x1f\x8b" {
        return Ok(DetectedFormat::Gzip);
    }
    Ok(DetectedFormat::Raw)
}

#[derive(Debug, Clone)]
pub enum UnpackOutput {
    /// Unpacked into a temporary directory containing verified relative files.
    Directory { dir: PathBuf, files: Vec<PathBuf> },
    /// Raw file preserved untouched (APK, standard.pak, etc.).
    RawFile(PathBuf),
    /// iPad unsigned IPA + restored standard.pak.
    IpaAndResourcePack {
        ipa: PathBuf,
        resource_pack: PathBuf,
    },
}

/// Checks a set of expected files/volumes on disk and reports which are valid vs missing/corrupt.
#[derive(Debug, Default)]
pub struct VolumeCheck {
    pub valid: Vec<PathBuf>,
    pub missing_or_corrupt: Vec<usize>,
}

pub fn check_files_on_disk(dir: &Path, expected: &[ArtifactFile]) -> VolumeCheck {
    let mut report = VolumeCheck::default();
    for (i, item) in expected.iter().enumerate() {
        let path = dir.join(&item.name);
        if verify_artifact_file(&path, item).is_ok() {
            report.valid.push(path);
        } else {
            report.missing_or_corrupt.push(i);
        }
    }
    report
}

pub fn verify_artifact_file(path: &Path, expected: &ArtifactFile) -> Result<()> {
    let meta = fs::metadata(path).with_context(|| format!("缺少文件：{}", expected.name))?;
    ensure!(meta.is_file(), "不是常规文件：{}", expected.name);
    ensure!(
        meta.len() == expected.bytes,
        "文件大小不符：{}（预期 {}，实际 {}）",
        expected.name,
        expected.bytes,
        meta.len()
    );
    let (_, actual_hash) = sha256_file(path)?;
    ensure!(
        actual_crc_eq(&actual_hash, &expected.sha256),
        "文件 SHA-256 校验失败：{}",
        expected.name
    );
    Ok(())
}

fn verify_restored(path: &Path, inner: &ArtifactFile) -> Result<()> {
    if inner.bytes != 0 {
        return verify_artifact_file(path, inner);
    }
    // Legacy ORIGINAL-SHA256SUMS has no length. All volumes have already
    // passed size and digest checks. Never infer the size from 7z padding.
    let (len, digest) = sha256_file(path)?;
    ensure!(
        len > 0 && digest.eq_ignore_ascii_case(&inner.sha256),
        "完整包校验失败"
    );
    Ok(())
}

fn actual_crc_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

pub fn unpack_zip(
    archive_path: &Path,
    dest_dir: &Path,
    limits: ExtractLimits,
    mut on_progress: impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    let file = File::open(archive_path).context("无法打开 ZIP 文件")?;
    let mut zip = ZipArchive::new(file).context("ZIP 文件格式无效")?;
    ensure!(zip.len() <= limits.max_files, "ZIP 文件数量超出上限");
    fs::create_dir_all(dest_dir)?;
    let canonical_root = dest_dir.canonicalize()?;

    let mut extracted = Vec::new();
    let mut total_bytes = 0u64;
    let mut buf = vec![0u8; 64 * 1024];

    for i in 0..zip.len() {
        let mut member = zip.by_index(i)?;
        ensure!(!member.encrypted(), "不支持加密的 ZIP 更新包");
        ensure!(!member.is_symlink(), "拒绝包含符号链接的 ZIP 更新包");
        let raw_name = member.name()?.into_owned();
        if member.is_dir() {
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() {
                let rel = validate_safe_rel_path(trimmed)?;
                let target = canonical_root.join(&rel);
                ensure!(target.starts_with(&canonical_root), "拒绝越界目录");
                fs::create_dir_all(target)?;
            }
            continue;
        }
        let rel = validate_safe_rel_path(&raw_name)?;
        let out_path = canonical_root.join(&rel);
        ensure!(out_path.starts_with(&canonical_root), "拒绝越界文件写入");

        let size = member.size();
        ensure!(size <= limits.max_single_file_bytes, "ZIP 单文件超出上限");
        total_bytes = total_bytes
            .checked_add(size)
            .filter(|&t| t <= limits.max_total_bytes)
            .context("ZIP 解压总大小超出上限")?;

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&out_path)?;
        let mut copied = 0u64;
        loop {
            let n = member.read(&mut buf)?;
            if n == 0 {
                break;
            }
            copied += n as u64;
            ensure!(copied <= size, "ZIP 解压实际长度超出声明");
            out.write_all(&buf[..n])?;
        }
        ensure!(copied == size, "ZIP 条目内容不完整");
        out.sync_all()?;
        drop(out);

        #[cfg(unix)]
        if let Some(mode) = member.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let perm = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
            fs::set_permissions(&out_path, fs::Permissions::from_mode(perm))?;
        }

        extracted.push(rel);
        on_progress(total_bytes);
    }
    Ok(extracted)
}

fn verify_and_sort_volumes(source_dir: &Path, expected: &[ArtifactFile]) -> Result<Vec<PathBuf>> {
    let mut pairs: Vec<(u32, PathBuf, &ArtifactFile)> = Vec::with_capacity(expected.len());
    let mut stem = None;
    for item in expected {
        let (name, ext) = item
            .name
            .rsplit_once(".7z.")
            .with_context(|| format!("无效的 7z 分卷文件名：{}", item.name))?;
        ensure!(
            !name.is_empty() && *stem.get_or_insert(name) == name,
            "分卷包名不一致"
        );
        ensure!(
            ext.len() == 3 && ext.bytes().all(|b| b.is_ascii_digit()),
            "分卷编号格式无效：{}",
            item.name
        );
        let num: u32 = ext.parse()?;
        let path = source_dir.join(&item.name);
        verify_artifact_file(&path, item)?;
        pairs.push((num, path, item));
    }
    pairs.sort_by_key(|(n, _, _)| *n);
    for (idx, (num, _, _)) in pairs.iter().enumerate() {
        ensure!(
            *num == (idx as u32) + 1,
            "分卷编号不连续：缺少第 {:03} 卷",
            idx + 1
        );
    }
    Ok(pairs.into_iter().map(|(_, p, _)| p).collect())
}

/// Executes ONLY the declared archive layer(s) after verifying all SHA-256 digests.
/// Never infers format from download route, file count, or size.
pub fn unpack_declared(
    packaging: Packaging,
    source_dir: &Path,
    files: &[ArtifactFile],
    inner: Option<&ArtifactFile>,
    temp_root: &Path,
    limits: ExtractLimits,
    mut on_progress: impl FnMut(u64),
) -> Result<UnpackOutput> {
    for file in files {
        crate::validate_filename(&file.name)?;
    }
    if let Some(original) = inner {
        crate::validate_filename(&original.name)?;
    }
    fs::create_dir_all(temp_root)?;
    match packaging {
        Packaging::Raw => {
            ensure!(files.len() == 1, "Raw 封装必须只包含 1 个文件");
            let path = source_dir.join(&files[0].name);
            verify_artifact_file(&path, &files[0])?;
            Ok(UnpackOutput::RawFile(path))
        }
        Packaging::Zip => {
            ensure!(files.len() == 1, "单 ZIP 封装必须只包含 1 个文件");
            let path = source_dir.join(&files[0].name);
            verify_artifact_file(&path, &files[0])?;
            ensure!(
                detect_magic(&path)? == DetectedFormat::Zip,
                "实际文件格式不是 ZIP"
            );
            let out_dir = temp_root.join("extracted");
            let extracted = unpack_zip(&path, &out_dir, limits, &mut on_progress)?;
            Ok(UnpackOutput::Directory {
                dir: out_dir,
                files: extracted,
            })
        }
        Packaging::TarGz => {
            ensure!(files.len() == 1, "单 TAR.GZ 封装必须只包含 1 个文件");
            let path = source_dir.join(&files[0].name);
            verify_artifact_file(&path, &files[0])?;
            ensure!(
                detect_magic(&path)? == DetectedFormat::Gzip,
                "实际文件格式不是 TAR.GZ"
            );
            let out_dir = temp_root.join("extracted");
            let extracted = tar_gz::unpack_tar_gz(&path, &out_dir, limits, &mut on_progress)?;
            Ok(UnpackOutput::Directory {
                dir: out_dir,
                files: extracted,
            })
        }
        Packaging::Sevenz => {
            ensure!(files.len() == 1, "单 7z 封装必须只包含 1 个文件");
            let path = source_dir.join(&files[0].name);
            verify_artifact_file(&path, &files[0])?;
            ensure!(
                detect_magic(&path)? == DetectedFormat::Sevenz,
                "实际文件格式不是 7z"
            );
            let out_dir = temp_root.join("extracted");
            let extracted = sevenz::unpack_single(&path, &out_dir, limits, &mut on_progress)?;
            Ok(UnpackOutput::Directory {
                dir: out_dir,
                files: extracted,
            })
        }
        Packaging::MultiVolume7zThenRaw
        | Packaging::MultiVolume7zThenZip
        | Packaging::MultiVolume7zThenTarGz => {
            let expected_inner = inner.context("分卷解包缺少 ORIGINAL-SHA256SUMS 完整包声明")?;
            let volumes = verify_and_sort_volumes(source_dir, files)?;
            ensure!(
                detect_magic(&volumes[0])? == DetectedFormat::Sevenz,
                "第一卷文件头不是有效的 7z 分卷"
            );
            let restored_dir = temp_root.join("restored");
            let restored_files =
                sevenz::unpack_volumes(&volumes, &restored_dir, limits, &mut on_progress)?;
            ensure!(
                restored_files.len() == 1
                    && restored_files[0].to_string_lossy() == expected_inner.name,
                "分卷还原产物与声明的完整包文件名不符"
            );
            let inner_path = restored_dir.join(&expected_inner.name);
            verify_restored(&inner_path, expected_inner)?;
            match packaging {
                Packaging::MultiVolume7zThenRaw => Ok(UnpackOutput::RawFile(inner_path)),
                Packaging::MultiVolume7zThenZip => {
                    ensure!(
                        detect_magic(&inner_path)? == DetectedFormat::Zip,
                        "还原的完整包不是有效的 ZIP"
                    );
                    let out_dir = temp_root.join("extracted");
                    let extracted = unpack_zip(&inner_path, &out_dir, limits, &mut on_progress)?;
                    let _ = fs::remove_dir_all(&restored_dir);
                    Ok(UnpackOutput::Directory {
                        dir: out_dir,
                        files: extracted,
                    })
                }
                Packaging::MultiVolume7zThenTarGz => {
                    ensure!(
                        detect_magic(&inner_path)? == DetectedFormat::Gzip,
                        "还原的完整包不是有效的 TAR.GZ"
                    );
                    let out_dir = temp_root.join("extracted");
                    let extracted =
                        tar_gz::unpack_tar_gz(&inner_path, &out_dir, limits, &mut on_progress)?;
                    let _ = fs::remove_dir_all(&restored_dir);
                    Ok(UnpackOutput::Directory {
                        dir: out_dir,
                        files: extracted,
                    })
                }
                _ => unreachable!(),
            }
        }
        Packaging::IpaAndMultiVolume7zRaw => {
            let expected_inner = inner.context("iPad 资源分卷缺少 standard.pak 声明")?;
            let (ipas, vols): (Vec<_>, Vec<_>) = files
                .iter()
                .cloned()
                .partition(|f| f.name.ends_with(".ipa"));
            ensure!(
                ipas.len() == 1 && !vols.is_empty(),
                "iPad 发布缺少 IPA 或资源分卷"
            );
            let ipa_path = source_dir.join(&ipas[0].name);
            verify_artifact_file(&ipa_path, &ipas[0])?;
            let volume_paths = verify_and_sort_volumes(source_dir, &vols)?;
            let restored_dir = temp_root.join("restored");
            let restored =
                sevenz::unpack_volumes(&volume_paths, &restored_dir, limits, &mut on_progress)?;
            ensure!(
                restored.len() == 1 && restored[0].to_string_lossy() == expected_inner.name,
                "iPad 资源分卷还原产物不符"
            );
            let pak_path = restored_dir.join(&expected_inner.name);
            verify_restored(&pak_path, expected_inner)?;
            Ok(UnpackOutput::IpaAndResourcePack {
                ipa: ipa_path,
                resource_pack: pak_path,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256_bytes;
    use std::process::Command;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "clannad-archive-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unpack_multi_volume_7z_copy_then_tar_gz_and_detect_corrupt_volume() {
        let root = temp_dir("7z-targz");
        let payload = root.join("payload");
        fs::create_dir_all(payload.join("app/tools")).unwrap();
        // Incompressible pseudo-random payload so .tar.gz exceeds 2 KiB and splits into multiple .7z volumes.
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let data: Vec<u8> = (0..10_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        fs::write(payload.join("app/clannad-remake"), &data).unwrap();
        fs::write(payload.join("app/tools/helper"), b"helper-data").unwrap();

        let tar_gz = root.join("clannad-remake-v2.3.0-linux-x86_64.tar.gz");
        assert!(
            Command::new("tar")
                .args(["-czf", tar_gz.to_str().unwrap(), "app"])
                .current_dir(&payload)
                .status()
                .unwrap()
                .success()
        );
        let (inner_len, inner_sha) = sha256_file(&tar_gz).unwrap();

        let vol_dir = root.join("vols");
        fs::create_dir_all(&vol_dir).unwrap();
        let stem = vol_dir.join("clannad-remake-v2.3.0-linux-x86_64.7z");
        assert!(
            Command::new("7z")
                .args([
                    "a",
                    "-t7z",
                    "-mx=0",
                    "-v2k",
                    stem.to_str().unwrap(),
                    tar_gz.file_name().unwrap().to_str().unwrap(),
                ])
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );

        let mut expected_vols = Vec::new();
        let mut names: Vec<_> = fs::read_dir(&vol_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert!(names.len() >= 2, "expected multiple volumes, got {names:?}");
        for name in names {
            let (bytes, sha256) = sha256_file(&vol_dir.join(&name)).unwrap();
            expected_vols.push(ArtifactFile {
                name,
                bytes,
                sha256,
                url_override: None,
            });
        }
        let inner = ArtifactFile {
            name: tar_gz.file_name().unwrap().to_string_lossy().into_owned(),
            bytes: inner_len,
            sha256: inner_sha,
            url_override: None,
        };

        let out = unpack_declared(
            Packaging::MultiVolume7zThenTarGz,
            &vol_dir,
            &expected_vols,
            Some(&inner),
            &root.join("tmp1"),
            ExtractLimits::default(),
            |_| {},
        )
        .unwrap();
        let UnpackOutput::Directory { dir, .. } = out else {
            panic!("expected directory");
        };
        assert_eq!(fs::read(dir.join("app/clannad-remake")).unwrap(), data);
        assert_eq!(
            fs::read(dir.join("app/tools/helper")).unwrap(),
            b"helper-data"
        );

        // Corrupt volume 2 and verify check_files_on_disk flags only volume 2 and unpack fails.
        let v2_path = vol_dir.join(&expected_vols[1].name);
        let mut v2_bytes = fs::read(&v2_path).unwrap();
        v2_bytes[0] ^= 0xFF;
        fs::write(&v2_path, &v2_bytes).unwrap();

        let check = check_files_on_disk(&vol_dir, &expected_vols);
        assert_eq!(check.missing_or_corrupt, vec![1]);
        assert!(
            unpack_declared(
                Packaging::MultiVolume7zThenTarGz,
                &vol_dir,
                &expected_vols,
                Some(&inner),
                &root.join("tmp2"),
                ExtractLimits::default(),
                |_| {},
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unpack_single_lzma2_7z_and_multi_file_encoded_header() {
        let root = temp_dir("7z-lzma2");
        let src = root.join("src");
        fs::create_dir_all(src.join("nested")).unwrap();
        let a = b"The quick brown fox jumps over the lazy dog. ".repeat(500);
        let b = (0..12000u32)
            .map(|i| ((i * 31) ^ (i >> 3)) as u8)
            .collect::<Vec<_>>();
        fs::write(src.join("a.txt"), &a).unwrap();
        fs::write(src.join("nested/b.bin"), &b).unwrap();

        let archive = root.join("compressed.7z");
        assert!(
            Command::new("7z")
                .args([
                    "a",
                    "-t7z",
                    archive.to_str().unwrap(),
                    "a.txt",
                    "nested/b.bin"
                ])
                .current_dir(&src)
                .status()
                .unwrap()
                .success()
        );
        let (bytes, sha256) = sha256_file(&archive).unwrap();
        let spec = ArtifactFile {
            name: "compressed.7z".into(),
            bytes,
            sha256,
            url_override: None,
        };
        let out = unpack_declared(
            Packaging::Sevenz,
            &root,
            &[spec],
            None,
            &root.join("out"),
            ExtractLimits::default(),
            |_| {},
        )
        .unwrap();
        let UnpackOutput::Directory { dir, .. } = out else {
            panic!("expected dir");
        };
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), a);
        assert_eq!(fs::read(dir.join("nested/b.bin")).unwrap(), b);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn zip_unpack_rejects_path_traversal() {
        let root = temp_dir("zip-evil");
        let zip_path = root.join("evil.zip");
        {
            let mut w = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            w.start_file("../escape.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(b"boom").unwrap();
            w.finish().unwrap();
        }
        let bytes = fs::read(&zip_path).unwrap();
        let spec = ArtifactFile {
            name: "evil.zip".into(),
            bytes: bytes.len() as u64,
            sha256: sha256_bytes(&bytes),
            url_override: None,
        };
        assert!(
            unpack_declared(
                Packaging::Zip,
                &root,
                &[spec],
                None,
                &root.join("out"),
                ExtractLimits::default(),
                |_| {},
            )
            .is_err()
        );
        assert!(!root.join("escape.txt").exists());
        let _ = fs::remove_dir_all(root);
    }
}
