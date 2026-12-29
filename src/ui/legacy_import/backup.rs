//! Remake archives never enter the original CLANNAD save converter.
mod package;
use super::*;
use package::{Prepared, Work};

pub(super) enum Outcome {
    Ready(Prepared),
    Saved(usize),
    Cancelled,
}

#[derive(Default)]
pub(super) struct Backup {
    pub job: Option<std::thread::JoinHandle<anyhow::Result<Outcome>>>,
    pub preview: Option<Prepared>,
    pub message: String,
}

#[cfg(any(target_os = "linux", target_os = "horizon"))]
fn choose(work: Work, export: bool) -> anyhow::Result<Outcome> {
    let prefix = if work.after {
        "Tomoyo-After"
    } else {
        "CLANNAD"
    };
    if export {
        #[cfg(target_os = "horizon")]
        let folder = {
            let folder = std::path::Path::new(clannad_remake::switch::SD_ROOT).join("exports");
            std::fs::create_dir_all(&folder)?;
            folder
        };
        #[cfg(target_os = "linux")]
        let folder = {
            let title = if work.after { "智代 After" } else { "CLANNAD 本篇" };
            let Some(folder) = rfd::FileDialog::new()
                .set_title(format!("导出{title}存档 · 选择保存位置"))
                .pick_folder()
            else {
                return Ok(Outcome::Cancelled);
            };
            folder
        };
        let path = folder.join(format!(
            "{prefix}-remake-{}.zip",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ));
        Ok(Outcome::Saved(work.export(&path)?))
    } else {
        #[cfg(target_os = "horizon")]
        let file = {
            // The console has no file picker: use the newest ZIP in the SD import folder.
            let folder = std::path::Path::new(clannad_remake::switch::SD_ROOT)
                .join("import")
                .join("remake-backups");
            let mut zips: Vec<_> = std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
                })
                .collect();
            zips.sort_by_key(|path| {
                path.metadata()
                    .and_then(|meta| meta.modified())
                    .ok()
            });
            let Some(file) = zips.pop() else {
                anyhow::bail!(
                    "请将 remake 导出的存档 ZIP 复制到 SD 卡的 switch/clannad-remake/import/remake-backups/ 后重试"
                );
            };
            file
        };
        #[cfg(target_os = "linux")]
        let file = {
            let title = if work.after { "智代 After" } else { "CLANNAD 本篇" };
            let Some(file) = rfd::FileDialog::new()
                .set_title(format!("导入{title}存档"))
                .add_filter("remake 存档", &["zip"])
                .pick_file()
            else {
                return Ok(Outcome::Cancelled);
            };
            file
        };
        Ok(Outcome::Ready(work.preview(&file)?))
    }
}

impl Ui {
    pub(super) fn pick_backup(&mut self, export: bool) {
        if self.view != View::LegacyImport || !matches!(self.legacy_import.stage, Stage::Home) {
            return;
        }
        self.flush_read_progress();
        let backup = &mut self.legacy_import.backup;
        if backup.job.is_some() || backup.preview.is_some() {
            return;
        }
        backup.message.clear();
        #[cfg(any(target_os = "linux", target_os = "horizon"))]
        {
            let work = Work {
                id: self.engine.story.id.clone(),
                dir: self.save_dir.clone(),
                nodes: self
                    .engine
                    .story
                    .nodes
                    .iter()
                    .map(|n| n.id.clone())
                    .collect(),
                after: self.book.linked,
            };
            match std::thread::Builder::new()
                .name("save-backup".into())
                .spawn(move || choose(work, export))
            {
                Ok(job) => backup.job = Some(job),
                Err(_) => backup.message = "无法打开存档选择器".into(),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "horizon")))]
        {
            let _ = export;
            backup.message = "当前平台暂不支持选择存档包".into();
        }
    }

    pub(super) fn poll_backup(&mut self) {
        let b = &mut self.legacy_import.backup;
        if !b.job.as_ref().is_some_and(|job| job.is_finished()) {
            return;
        }
        let result = b
            .job
            .take()
            .unwrap()
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("存档操作意外中断")));
        match result {
            Ok(Outcome::Ready(data)) => b.preview = Some(data),
            Ok(Outcome::Saved(n)) => b.message = format!("已导出 {n} 项存档数据"),
            Ok(Outcome::Cancelled) => {}
            Err(e) => b.message = e.to_string(),
        }
    }

    pub(super) fn restore_backup(&mut self) {
        let Some(data) = self.legacy_import.backup.preview.take() else {
            return;
        };
        if let Err(e) = data.install(&self.save_dir) {
            self.legacy_import.backup.message = e.to_string();
            return;
        }
        // No pending chapter or slot may overwrite the newly restored resume.
        self.director.state.flags.clear();
        self.director.state.message = None;
        self.read_dirty = false;
        self.pending_read_count = 0;
        self.timeline = timeline::Timeline::new(&self.save_dir);
        self.reload_imported_progress();
        self.legacy_import.undo = None;
        if self.book.linked {
            self.book = Default::default();
            self.open_book();
        } else {
            self.refresh_extras();
        }
        self.legacy_import.backup.message = "导入完成，已保留原进度备份".into();
    }
}
