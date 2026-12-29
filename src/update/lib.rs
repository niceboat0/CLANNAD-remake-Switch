//! Platform-agnostic update core shared by CLANNAD remake and clannad-updater.
pub mod archive;
pub mod content_pack;
pub mod expansion;
pub mod manifest;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

pub const REPO: &str = "MuRongxin/CLANNAD-remake";

/// Supported engine capabilities advertised to content manifests.
pub const ENGINE_CAPABILITIES: &[&str] = &[
    "art_group_v1",
    "art_q98_v1",
    "art_thumbnail_v1",
    "overlay_ui_v1",
    "overlay_text_v1",
    "overlay_direction_v1",
    "overlay_story_v1",
    "overlay_timeline_v1",
    "expansion_v1",
    "expansion_delta_v2",
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkId {
    Main,
    TomoyoAfter,
    Hikari,
}

impl WorkId {
    pub const ALL: [Self; 3] = [Self::Main, Self::TomoyoAfter, Self::Hikari];
    pub const EXPANSIONS: [Self; 2] = [Self::TomoyoAfter, Self::Hikari];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::TomoyoAfter => "tomoyo-after",
            Self::Hikari => "hikari",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "main" => Some(Self::Main),
            "tomoyo-after" | "tomoyo-after-june-28-after-08" => Some(Self::TomoyoAfter),
            "hikari" | "clannad-hikari-mimamoru-sakamichi-de" => Some(Self::Hikari),
            _ => None,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Main => "CLANNAD 本篇",
            Self::TomoyoAfter => "智代 After",
            Self::Hikari => "被光守望着的坡道",
        }
    }

    pub fn story_id(&self) -> &'static str {
        match self {
            Self::Main => "clannad-opening",
            Self::TomoyoAfter => "tomoyo-after-june-28-after-08",
            Self::Hikari => "clannad-hikari-mimamoru-sakamichi-de",
        }
    }

    pub fn is_expansion(&self) -> bool {
        !matches!(self, Self::Main)
    }
}

pub fn sha256_bytes(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn sha256_file(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path).with_context(|| format!("无法打开文件 {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((total, format!("{:x}", hasher.finalize())))
}

pub fn valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn valid_sha1_hex(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn parse_semver(text: &str) -> Option<[u32; 3]> {
    let text = text.strip_prefix('v').unwrap_or(text);
    let mut parts = text.split('.');
    let mut numbers = [0u32; 3];
    for number in &mut numbers {
        let piece = parts.next()?;
        if piece.is_empty()
            || piece.len() > 5
            || (piece.len() > 1 && piece.starts_with('0'))
            || !piece.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *number = piece.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

pub fn version_satisfies(current: &str, min: Option<&str>, max: Option<&str>) -> bool {
    let Some(cur) = parse_semver(current) else {
        return false;
    };
    if let Some(min_v) = min {
        let Some(m) = parse_semver(min_v) else {
            return false;
        };
        if cur < m {
            return false;
        }
    }
    if let Some(max_v) = max {
        let Some(m) = parse_semver(max_v) else {
            return false;
        };
        if cur > m {
            return false;
        }
    }
    true
}

pub fn engine_supports_capabilities(required: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|cap| !ENGINE_CAPABILITIES.contains(&cap.as_str()))
        .cloned()
        .collect()
}

/// Validates a relative archive/content path against traversal, absolute paths,
/// backslashes, control characters, and Windows drive prefixes.
pub fn validate_safe_rel_path(raw: &str) -> Result<PathBuf> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 512
            && !raw.starts_with('/')
            && !raw.ends_with('/')
            && !raw.contains('\\')
            && !raw.bytes().any(|b| b < 0x20 || b == 0x7f),
        "路径格式无效：{raw}"
    );
    let path = Path::new(raw);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_str().context("路径包含无效 UTF-8")?;
                ensure!(
                    !s.is_empty() && s != "." && s != ".." && !s.contains(':'),
                    "路径包含不允许的段：{raw}"
                );
                clean.push(part);
            }
            _ => anyhow::bail!("拒绝越界路径：{raw}"),
        }
    }
    ensure!(!clean.as_os_str().is_empty(), "路径为空");
    Ok(clean)
}

/// Validates a single flat filename (no slashes, no traversal).
pub fn validate_filename(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 240
            && !name.contains('/')
            && !name.contains('\\')
            && !name.contains("..")
            && name != "."
            && !name.contains(':')
            && !name.bytes().any(|b| b < 0x20 || b == 0x7f),
        "文件名无效：{name}"
    );
    Ok(())
}

/// Atomically writes bytes to `path` via sibling temporary file + fsync + rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("目标路径缺少父目录")?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|s| s.to_str()).unwrap_or("file"),
        std::process::id()
    ));
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Returns available bytes for the filesystem containing `path` (creating or
/// walking up to an existing ancestor directory).
pub fn available_disk_bytes(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    #[cfg(target_os = "linux")]
    {
        rustix::fs::statvfs(probe)
            .ok()
            .map(|s| s.f_bavail.saturating_mul(s.f_frsize))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = probe;
        None
    }
}

pub fn check_disk_space(path: &Path, required_bytes: u64) -> Result<Option<u64>> {
    if let Some(free) = available_disk_bytes(path) {
        ensure!(
            free >= required_bytes,
            "磁盘空间不足：需要 {:.1} MB，当前可用 {:.1} MB",
            required_bytes as f64 / 1e6,
            free as f64 / 1e6
        );
        return Ok(Some(free));
    }
    Ok(None)
}

pub fn current_platform_key() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x86_64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    {
        "android-arm64"
    }
    #[cfg(all(target_os = "ios", target_arch = "aarch64"))]
    {
        "ios-arm64"
    }
    #[cfg(target_os = "horizon")]
    {
        "switch-offline"
    }
    #[cfg(not(any(
        target_os = "horizon",
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "android", target_arch = "aarch64"),
        all(target_os = "ios", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}
