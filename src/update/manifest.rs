//! Offline-compatible subset of the update manifest types used by the Switch branch.
//!
//! The signed v2 manifest and online downloader are intentionally not part of the Switch
//! build: the console updates from a manually prepared SD card (see UPDATE_SYSTEM.md).
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveTiming {
    NextRenderAfterTransition,
    NextViewOpen,
    NextSceneOrPlayback,
    ReturnToTitleAfterSaveCheck,
    NextLaunch,
}

impl EffectiveTiming {
    pub fn label(self) -> &'static str {
        match self {
            Self::NextRenderAfterTransition => "下次显示时生效（转场中则等待转场结束）",
            Self::NextViewOpen => "下次打开对应页面时生效",
            Self::NextSceneOrPlayback => "下次载入场景或播放片段时生效",
            Self::ReturnToTitleAfterSaveCheck => "回到标题页并通过旧档兼容检查后生效",
            Self::NextLaunch => "重启游戏后生效",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Packaging {
    Raw,
    Zip,
    TarGz,
    Sevenz,
    #[serde(rename = "multi_volume_7z_then_raw", alias = "multi_volume7z_then_raw")]
    MultiVolume7zThenRaw,
    #[serde(rename = "multi_volume_7z_then_zip", alias = "multi_volume7z_then_zip")]
    MultiVolume7zThenZip,
    #[serde(
        rename = "multi_volume_7z_then_tar_gz",
        alias = "multi_volume7z_then_tar_gz"
    )]
    MultiVolume7zThenTarGz,
    #[serde(
        rename = "ipa_and_multi_volume_7z_raw",
        alias = "ipa_and_multi_volume_7z_raw"
    )]
    IpaAndMultiVolume7zRaw,
}

impl Packaging {
    pub fn is_multi_volume(self) -> bool {
        matches!(
            self,
            Self::MultiVolume7zThenRaw
                | Self::MultiVolume7zThenZip
                | Self::MultiVolume7zThenTarGz
                | Self::IpaAndMultiVolume7zRaw
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactFile {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub url_override: Option<String>,
}

impl ArtifactFile {
    pub fn validate(&self) -> Result<()> {
        crate::validate_filename(&self.name)?;
        ensure!(self.bytes > 0, "文件大小无效：{}", self.name);
        ensure!(
            crate::valid_sha256_hex(&self.sha256),
            "文件哈希无效：{}",
            self.name
        );
        Ok(())
    }
}
