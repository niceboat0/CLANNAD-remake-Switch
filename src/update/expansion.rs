//! Independent lifecycle management for expansion works (Tomoyo After, Hikari).
//!
//! Guarantees:
//! - Expansions release and install independently of the main game binary.
//! - First install gets the latest full revision; subsequent updates use deltas.
//! - Uninstalling an expansion removes only managed remake assets & optional caches,
//!   NEVER touching `saves/<story_id>/` or player-supplied original game directories.
use crate::{WorkId, atomic_write, content_pack::ContentOverlayStore};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledExpansion {
    pub work: WorkId,
    pub revision: u32,
    pub installed_at: String,
    pub source_tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpansionStatus {
    NotInstalled,
    InstalledManaged(InstalledExpansion),
    /// A local authoring directory enabled by a developer build.
    BundledFallback(PathBuf),
}

pub struct ExpansionStore {
    data_local_dir: PathBuf,
}

impl ExpansionStore {
    pub fn new(data_local_dir: PathBuf) -> Self {
        Self { data_local_dir }
    }

    pub fn work_root(&self, work: &WorkId) -> PathBuf {
        self.data_local_dir.join("expansions").join(work.as_str())
    }

    pub fn active_dir(&self, work: &WorkId) -> PathBuf {
        let active = self.work_root(work).join("active");
        // A process may have exited between the two directory renames.
        if !active.exists() && self.previous_dir(work).is_dir() {
            return self.previous_dir(work);
        }
        active
    }

    fn previous_dir(&self, work: &WorkId) -> PathBuf {
        self.work_root(work).join("previous")
    }

    pub fn content_store(&self, work: WorkId) -> ContentOverlayStore {
        ContentOverlayStore::new(&self.data_local_dir.join("content"), work)
    }

    pub fn status(&self, work: &WorkId, fallback_dirs: &[PathBuf]) -> ExpansionStatus {
        let dir = self.active_dir(work);
        let state = dir.join(".installed.json");
        if let Ok(bytes) = fs::read(state)
            && let Ok(meta) = serde_json::from_slice::<InstalledExpansion>(&bytes)
            && &meta.work == work
            && meta.revision > 0
            && self.validate_installed_layout(work, &dir).is_ok()
        {
            return ExpansionStatus::InstalledManaged(meta);
        }
        for dir in fallback_dirs {
            if self.validate_installed_layout(work, dir).is_ok() {
                return ExpansionStatus::BundledFallback(dir.clone());
            }
        }
        ExpansionStatus::NotInstalled
    }

    /// Resolves the active remake resource root for an expansion work.
    pub fn resolve_remake_dir(&self, work: &WorkId, fallback_dirs: &[PathBuf]) -> Option<PathBuf> {
        match self.status(work, fallback_dirs) {
            ExpansionStatus::InstalledManaged(_) => Some(self.active_dir(work)),
            ExpansionStatus::BundledFallback(dir) => Some(dir),
            ExpansionStatus::NotInstalled => None,
        }
    }

    pub fn installed_revision(&self, work: &WorkId) -> u32 {
        let ExpansionStatus::InstalledManaged(meta) = self.status(work, &[]) else {
            return 0;
        };
        let base = meta.revision;
        if *work == WorkId::TomoyoAfter {
            // Each Tomoyo delta commits a complete edition with a single revision.
            return base;
        }
        // Status is queried per frame. Blob verification belongs at activation.
        let overlay = self.content_store(work.clone()).recorded_revision();
        base.max(overlay)
    }

    fn validate_installed_layout(&self, work: &WorkId, dir: &Path) -> Result<()> {
        ensure!(dir.is_dir(), "追加篇章目录不存在");
        match work {
            WorkId::TomoyoAfter => {
                for req in [
                    "layout.json",
                    "scenes.json",
                    "nodes.json",
                    "stage.json",
                    "sources.json",
                    "presentation.json",
                    "ui/title.webp",
                ] {
                    ensure!(
                        dir.join(req).is_file(),
                        "《智代 After》资源缺少必要文件：{req}"
                    );
                }
            }
            WorkId::Hikari => {
                ensure!(
                    dir.join("expansion.json").is_file() || dir.join("layout.json").is_file(),
                    "《被光守望着的坡道》资源缺少清单文件"
                );
            }
            WorkId::Main => anyhow::bail!("主篇不是追加篇章"),
        }
        Ok(())
    }

    /// Atomically installs (or upgrades) an unpacked full expansion package.
    /// Keeps `previous/` during swap so failures preserve any prior installation.
    pub fn install_full_from_dir(
        &self,
        work: &WorkId,
        revision: u32,
        source_tag: &str,
        unpacked_dir: &Path,
    ) -> Result<InstalledExpansion> {
        ensure!(work.is_expansion(), "不能将主篇作为追加篇章安装");
        ensure!(revision > 0, "追加篇章修订号无效");

        // Support either direct layout at root or nested `assets/<work>/` inside the archive.
        let payload_dir = if self.validate_installed_layout(work, unpacked_dir).is_ok() {
            unpacked_dir.to_path_buf()
        } else {
            let nested = unpacked_dir.join("assets").join(work.as_str());
            self.validate_installed_layout(work, &nested)
                .context("解压后的追加篇章目录结构无效")?;
            nested
        };

        let root = self.work_root(work);
        fs::create_dir_all(&root)?;
        let staged = root.join(format!("staging-{}", std::process::id()));
        if staged.exists() {
            fs::remove_dir_all(&staged)?;
        }
        let result = (|| {
            copy_dir_recursive(&payload_dir, &staged)?;
            self.activate_staged(work, revision, source_tag, &staged)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staged);
        }
        result
    }

    /// Consume the already verified local payload, reusing unchanged files
    /// linked from the previous edition instead of copying all artwork again.
    pub fn install_verified_edition(
        &self,
        work: &WorkId,
        revision: u32,
        tag: &str,
        payload: &Path,
    ) -> Result<InstalledExpansion> {
        ensure!(work.is_expansion() && revision > 0, "追加篇章标识无效");
        let scratch = self.work_root(work).join(".unpack").canonicalize()?;
        let dir = payload.canonicalize()?;
        ensure!(
            dir.starts_with(&scratch) && dir != scratch,
            "已校验篇章必须位于暂存目录"
        );
        self.activate_staged(work, revision, tag, &dir)
    }

    fn activate_staged(
        &self,
        work: &WorkId,
        revision: u32,
        source_tag: &str,
        staged: &Path,
    ) -> Result<InstalledExpansion> {
        self.validate_installed_layout(work, staged)?;
        let meta = InstalledExpansion {
            work: work.clone(),
            revision,
            installed_at: chrono::Utc::now().to_rfc3339(),
            source_tag: source_tag.to_owned(),
        };
        // The revision moves atomically with the resources it describes.
        atomic_write(
            &staged.join(".installed.json"),
            &serde_json::to_vec_pretty(&meta)?,
        )?;
        let active = self.work_root(work).join("active");
        let previous = self.previous_dir(work);
        if previous.exists() {
            if active.exists() {
                fs::remove_dir_all(&previous)?;
            } else {
                fs::rename(&previous, &active)?;
            }
        }
        let updates = self.content_store(work.clone());
        let stale = self.work_root(work).join("previous-content");
        if stale.exists() {
            fs::remove_dir_all(&stale)?;
        }
        let had_active = active.exists();
        if had_active {
            fs::rename(&active, &previous)?;
        }
        let result = (|| -> std::io::Result<()> {
            if updates.dir().exists() {
                fs::rename(updates.dir(), &stale)?;
            }
            fs::rename(staged, &active)
        })();
        if let Err(err) = result {
            if had_active {
                fs::rename(&previous, &active)?;
            }
            if stale.exists() && !updates.dir().exists() {
                fs::rename(&stale, updates.dir())?;
            }
            return Err(err.into());
        }
        let _ = fs::remove_dir_all(stale);
        if had_active {
            let _ = fs::remove_dir_all(&previous);
        }
        Ok(meta)
    }

    /// Uninstalls managed remake assets and optional cached HD/overlay files for `work`.
    /// Strictly preserves `saves/<story_id>/` (saves, read logs, timeline, gallery, achievements)
    /// and player-supplied original game directories!
    pub fn uninstall(&self, work: &WorkId, also_remove_managed_hd: bool) -> Result<()> {
        ensure!(work.is_expansion(), "不能卸载游戏本篇");
        let exp_dir = self.work_root(work);
        if exp_dir.exists() {
            fs::remove_dir_all(&exp_dir)?;
        }
        let content_dir = self.data_local_dir.join("content").join(work.as_str());
        if content_dir.exists() {
            fs::remove_dir_all(&content_dir)?;
        }
        if also_remove_managed_hd {
            let hd_dir = self
                .data_local_dir
                .join("assets")
                .join(work.as_str())
                .join("art-upscaled/imported");
            if hd_dir.exists() {
                fs::remove_dir_all(&hd_dir)?;
            }
        }
        // Notice: `saves/<story_id>/` and `<config>/tomoyo-after.json` (player original link) are NEVER touched!
        Ok(())
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        ensure!(!ty.is_symlink(), "追加篇章包禁止包含符号链接");
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expansion_install_update_uninstall_preserves_saves_and_reinstall_restores() {
        let root = std::env::temp_dir().join(format!("clannad-exp-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let store = ExpansionStore::new(root.clone());

        // Create player saves for BOTH main and Tomoyo After.
        let main_save = root
            .join("saves")
            .join(WorkId::Main.story_id())
            .join("slot-1.json");
        let ta_save = root
            .join("saves")
            .join(WorkId::TomoyoAfter.story_id())
            .join("slot-1.json");
        atomic_write(&main_save, b"{\"main\":1}").unwrap();
        atomic_write(&ta_save, b"{\"tomoyo_after\":42}").unwrap();

        assert_eq!(
            store.status(&WorkId::TomoyoAfter, &[]),
            ExpansionStatus::NotInstalled
        );

        // Prepare unpacked Tomoyo After remake package.
        let src = root.join("unpacked");
        fs::create_dir_all(src.join("assets/tomoyo-after/ui")).unwrap();
        for f in [
            "layout.json",
            "scenes.json",
            "nodes.json",
            "stage.json",
            "sources.json",
            "presentation.json",
            "ui/title.webp",
        ] {
            fs::write(src.join("assets/tomoyo-after").join(f), b"{}").unwrap();
        }

        let installed = store
            .install_full_from_dir(&WorkId::TomoyoAfter, 1, "expansion-tomoyo-after-r1", &src)
            .unwrap();
        assert_eq!(installed.revision, 1);
        assert!(matches!(
            store.status(&WorkId::TomoyoAfter, &[]),
            ExpansionStatus::InstalledManaged(_)
        ));
        assert!(
            store
                .resolve_remake_dir(&WorkId::TomoyoAfter, &[])
                .is_some()
        );

        // Uninstall must delete managed remake assets while keeping BOTH saves untouched!
        store.uninstall(&WorkId::TomoyoAfter, true).unwrap();
        assert_eq!(
            store.status(&WorkId::TomoyoAfter, &[]),
            ExpansionStatus::NotInstalled
        );
        assert_eq!(fs::read(&main_save).unwrap(), b"{\"main\":1}");
        assert_eq!(fs::read(&ta_save).unwrap(), b"{\"tomoyo_after\":42}");

        // Reinstall restores active expansion and existing save is still readable!
        store
            .install_full_from_dir(&WorkId::TomoyoAfter, 2, "expansion-tomoyo-after-r2", &src)
            .unwrap();
        assert_eq!(store.installed_revision(&WorkId::TomoyoAfter), 2);
        assert_eq!(fs::read(&ta_save).unwrap(), b"{\"tomoyo_after\":42}");

        let _ = fs::remove_dir_all(root);
    }
}
