//! Linux HD artwork setup. A selection adds to the library, never replaces it.
use super::{
    Action, Frame, Ui, View,
    settings::SettingChange,
    settings_design::{ACCENT, MUTED, rounded_all_corners},
};
use crate::render::hd_art::{self, Coverage, Progress};
use std::{
    collections::{BTreeSet, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
};

#[derive(Clone, Debug)]
pub enum Control {
    Open,
    Pick,
    Cancel,
    Page(i32),
}

#[derive(Default)]
pub(super) struct State {
    pub prompt: Option<Prompt>,
    job: Option<Job>,
    progress: Progress,
}

pub(super) struct Prompt {
    pub title: &'static str,
    pub detail: String,
    pub sections: Vec<String>,
    pub page: usize,
}

struct Job {
    cancel: Arc<AtomicBool>,
    progress: Receiver<Progress>,
    result: Receiver<anyhow::Result<String>>,
}

impl Prompt {
    pub const PAGE_SIZE: usize = 6;

    pub fn page_count(&self) -> usize {
        self.sections.len().div_ceil(Self::PAGE_SIZE).max(1)
    }

    pub fn visible_sections(&self) -> &[String] {
        let first = self.page * Self::PAGE_SIZE;
        &self.sections[first..(first + Self::PAGE_SIZE).min(self.sections.len())]
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

fn status(c: Coverage) -> (String, &'static str) {
    if c.installed() == 0 {
        ("未安装".into(), "选择资源包")
    } else if c.missing() > 0 {
        ("资源不完整".into(), "补充资源包")
    } else if c.quad == 0 {
        ("已就绪 · 2×".into(), "升级至 4×")
    } else if c.double > 0 {
        (
            format!("混合 · 4× {}%", 100 * c.quad / c.total),
            "继续升级至 4×",
        )
    } else {
        ("已就绪 · 4×".into(), "重新导入")
    }
}

// Collapse contiguous dates only. Avoid reporting unplayed dates in a gap.
fn ranges(values: BTreeSet<u32>, label: impl Fn(u32) -> String) -> Vec<String> {
    let mut items = values.into_iter().peekable();
    let mut rows = vec![];
    while let Some(first) = items.next() {
        let mut last = first;
        while items.peek() == Some(&(last + 1)) {
            last = items.next().unwrap();
        }
        let mut row = label(first);
        if first != last {
            row.push('～');
            row.push_str(&label(last));
        }
        rows.push(row);
    }
    rows
}

impl Ui {
    // Use the story's actual references, not ZIP filenames or part numbers.
    // A shared background may appear on several dates or routes.
    fn missing_sections(&self, pack: &hd_art::Pack) -> Vec<String> {
        let mut resources = HashSet::new();
        let mut extra = BTreeSet::new();
        let mut days = BTreeSet::new();
        let mut after = BTreeSet::new();
        let mut routes = BTreeSet::new();
        for path in pack.missing_paths() {
            let path = path.trim_start_matches("assets/art/");
            let Some((folder, file)) = path.split_once('/') else {
                extra.insert("开场与标题画面");
                continue;
            };
            match folder {
                "opening-v3" | "opening-v4" | "title-v1" => {
                    extra.insert("开场与标题画面");
                }
                "calendar-v1" => {
                    extra.insert("日期标题页");
                }
                "scene-lighting" => {
                    extra.insert("场景光照差分");
                }
                _ => {
                    resources.insert(file.trim_end_matches(".png"));
                    if let Some(n) = folder.strip_prefix("after").and_then(|s| s.parse().ok()) {
                        after.insert(n);
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        for node in &self.engine.story.nodes {
            if !resources.contains(node.background.as_str())
                && !node
                    .portraits
                    .iter()
                    .any(|p| resources.contains(p.as_str()))
            {
                continue;
            }
            let Some(entry) = self.archive.scene_entry(node) else {
                continue;
            };
            if !seen.insert(entry) {
                continue;
            }
            let Some((date, route)) = super::timeline::chapter_and_route(entry) else {
                continue;
            };
            if let Some(number) = date.strip_prefix("after-").and_then(|v| v.parse().ok()) {
                after.insert(number);
            } else if date == "prologue" {
                extra.insert("雪原序章");
            } else if let Ok(day) = date.replace('-', "").parse::<u32>() {
                days.insert(day);
                if route != "共通线" {
                    routes.insert(route);
                }
            }
        }
        let mut rows: Vec<_> = extra.into_iter().map(String::from).collect();
        for span in ranges(days, |d| format!("{}月{}日", d / 100, d % 100)) {
            rows.push(format!("学园篇 · {span}"));
        }
        for route in routes {
            rows.push(format!("学园篇 · {route}"));
        }
        for span in ranges(after, |n| format!("第 {n} 章")) {
            rows.push(format!("After Story · {span}"));
        }
        if rows.is_empty() {
            rows.push("其他场景及共用素材".into());
        }
        rows
    }

    pub(super) fn open_hd_import(&mut self) {
        if self.view != View::Settings
            || self.settings_tab != 0
            || self.settings.original_art
            || self.hd_import.busy()
            || self.panel.reset.is_some()
        {
            return;
        }
        let pack = hd_art::installed();
        let c = pack.coverage();
        let mut sections = Vec::new();
        let (title, detail) = if c.installed() == 0 {
            (
                "导入高清素材",
                "尚未安装高清素材。下一步将打开文件选择窗口。\n请选择全部高清 ZIP，可混选 2× 和 4×。\n游戏会自动解压并启用，无需重启。".into(),
            )
        } else if c.missing() > 0 {
            sections = self.missing_sections(&pack);
            (
                "补充高清素材",
                format!("缺少 {} 张高清图，涉及以下章节或场景", c.missing()),
            )
        } else if c.double > 0 {
            (
                "升级高清素材",
                format!(
                    "还有 {} 张图片可从 2× 升级至 4×。\n请在接下来的窗口中选择一个或多个 4× ZIP。\n未升级的图片将继续使用 2× 素材。",
                    c.double
                ),
            )
        } else {
            (
                "重新导入高清素材",
                "当前已安装完整的 4× 高清素材。\n请选择要更新或修复的 ZIP，已有素材不会降级。".into(),
            )
        };
        self.confirmation.begin_overlay();
        self.panel.focus = None;
        self.buttons.clear();
        self.hd_import.prompt = Some(Prompt {
            title,
            detail,
            sections,
            page: 0,
        });
    }

    pub(super) fn hd_control(&mut self, control: Control) {
        match control {
            Control::Open => self.open_hd_import(),
            Control::Page(delta) => {
                if let Some(prompt) = &mut self.hd_import.prompt {
                    let next = (prompt.page as i32 + delta).clamp(0, prompt.page_count() as i32 - 1)
                        as usize;
                    if next != prompt.page {
                        prompt.page = next;
                        self.panel.focus = None;
                    }
                }
            }
            Control::Cancel => {
                if self.hd_import.prompt.take().is_some() {
                    self.panel.focus = None;
                    self.buttons.clear();
                } else if let Some(job) = &self.hd_import.job {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Control::Pick => {
                if self.hd_import.prompt.take().is_none() {
                    return;
                }
                self.panel.focus = None;
                self.buttons.clear();
                // No file dialog (or ZIP importer) on the Switch.
                #[cfg(target_os = "horizon")]
                let paths: Vec<std::path::PathBuf> = Vec::new();
                #[cfg(not(target_os = "horizon"))]
                let Some(paths) = rfd::FileDialog::new()
                    .set_title("选择一个或多个高清素材 ZIP")
                    .add_filter("高清素材包", &["zip"])
                    .pick_files()
                else {
                    return;
                };
                if paths.is_empty() {
                    return;
                }
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = cancel.clone();
                let (tx, progress) = mpsc::channel();
                let (done, result) = mpsc::channel();
                self.hd_import.progress = Progress {
                    parts: paths.len(),
                    ..Default::default()
                };
                let task = std::thread::Builder::new()
                    .name("hd-import".into())
                    .spawn(move || {
                        let outcome = hd_art::import_zips(&paths, &stop, &tx).map(|report| {
                            if report.outdated > 0 {
                                format!(
                                    "已导入 {} 张，跳过 {} 项过期素材",
                                    report.added, report.outdated
                                )
                            } else if report.added == 0 {
                                "已有同等或更高画质，无需重复导入".into()
                            } else {
                                format!("已导入 {} 张高清图", report.added)
                            }
                        });
                        let _ = done.send(outcome);
                    });
                match task {
                    Ok(_) => {
                        self.hd_import.job = Some(Job {
                            cancel,
                            progress,
                            result,
                        })
                    }
                    Err(e) => self.notify(format!("无法启动导入：{e}")),
                }
            }
        }
    }

    pub(super) fn poll_hd_import(&mut self) {
        let Some(job) = &self.hd_import.job else {
            return;
        };
        if let Some(p) = job.progress.try_iter().last() {
            self.hd_import.progress = p;
        }
        let result = match job.result.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("导入任务中断")),
        };
        self.hd_import.job = None;
        match result {
            Ok(message) => {
                self.settings.hd_art = true;
                self.notify(message);
                self.save_settings();
            }
            Err(error) => self.notify(format!("{error:#}")),
        }
    }

    pub(super) fn draw_hd_controls(&mut self, f: &mut Frame, y: f32) {
        let c = hd_art::installed().coverage();
        let enabled = c.installed() > 0 && self.settings.hd_art;
        let busy = self.hd_import.busy();
        self.labeled_settings_toggle(
            f,
            "hd_art",
            [375., y, 108., 40.],
            if enabled { "开启" } else { "关闭" },
            enabled,
            (!busy).then_some(Action::Setting(SettingChange::HdArt)),
        );
        let (label, button) = status(c);
        f.text(
            "hd_status",
            if busy {
                "正在导入".to_owned()
            } else {
                label
            },
            [485., y + 10., 163., 28.],
            16.,
            MUTED,
        );
        self.settings_button(
            f,
            "hd_import",
            if busy { "取消导入" } else { button },
            [650., y + 1., 156., 38.],
            Action::Hd(if busy { Control::Cancel } else { Control::Open }),
            true,
            false,
        );
        if busy {
            let p = self.hd_import.progress;
            let text = if p.total == 0 {
                format!("检查资源包  {} / {}", p.part, p.parts)
            } else {
                format!(
                    "正在导入  {} / {}  ·  {}%",
                    p.done,
                    p.total,
                    p.done * 100 / p.total
                )
            };
            f.text("hd_progress", text, [835., 470., 310., 32.], 18., ACCENT);
            rounded_all_corners(f, [835., 507., 310., 6.], [0.17, 0.43, 0.34, 0.15], 3., 0.);
            if p.total != 0 {
                if p.done > 0 {
                    rounded_all_corners(
                        f,
                        [835., 507., 310. * p.done as f32 / p.total as f32, 6.],
                        [0.17, 0.48, 0.37, 1.],
                        3.,
                        0.,
                    );
                }
                f.text(
                    "hd_space",
                    format!(
                        "第 {} / {} 包  ·  可用 {:.1} GB",
                        p.part,
                        p.parts,
                        p.free_bytes as f64 / 1e9
                    ),
                    [835., 526., 310., 28.],
                    15.,
                    MUTED,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::{Key, NamedKey};

    #[test]
    fn hd_actions_follow_coverage_including_mixed_and_incomplete() {
        for (double, quad, button) in [
            (0, 0, "选择资源包"),
            (4, 1, "补充资源包"),
            (10, 0, "升级至 4×"),
            (3, 7, "继续升级至 4×"),
            (0, 10, "重新导入"),
        ] {
            let (label, action) = status(Coverage {
                total: 10,
                double,
                quad,
            });
            assert_eq!(action, button);
            if double == 3 {
                assert!(label.contains("70%"));
            }
        }
        assert_eq!(
            ranges(BTreeSet::from([1, 2, 3, 5, 7, 8]), |n| n.to_string()),
            ["1～3", "5", "7～8"]
        );
    }

    #[test]
    fn hd_prompt_blocks_background_actions_and_escape_closes_only_the_prompt() {
        let (mut ui, path) = super::super::tests::temporary_ui("hd-prompt");
        ui.settings.no_window_animation = true;
        ui.perform(Action::Open(View::Settings));
        ui.menu.tick(1000, false);
        ui.perform(Action::SettingsTab(0));
        ui.settings.original_art = false;
        let before = ui.settings.hd_art;
        if hd_art::available() {
            ui.perform(Action::Hd(Control::Open));
        } else {
            ui.perform(Action::Setting(SettingChange::HdArt));
            assert_eq!(ui.hd_import.prompt.as_ref().unwrap().title, "导入高清素材");
        }
        let frame = ui.frame();
        let prompt = ui.hd_import.prompt.as_ref().unwrap();
        assert!(
            frame
                .text
                .iter()
                .any(|t| t.id == "confirm_detail" && t.value == prompt.detail)
        );
        assert!(
            frame
                .text
                .iter()
                .any(|t| t.id == "hd_import_heading" && t.value == prompt.title)
        );
        assert!(ui.buttons.iter().all(|b| matches!(b.action, Action::Hd(_))));
        if prompt.page_count() > 1 {
            ui.key_pressed(&Key::Named(NamedKey::PageDown));
            assert_eq!(ui.hd_import.prompt.as_ref().unwrap().page, 1);
            ui.wheel(1.);
            assert_eq!(ui.hd_import.prompt.as_ref().unwrap().page, 0);
        }
        ui.perform(Action::SettingsTab(3));
        assert_eq!(ui.settings_tab, 0);
        ui.key_pressed(&Key::Named(NamedKey::Escape));
        assert!(ui.hd_import.prompt.is_none());
        assert_eq!(ui.view, View::Settings);
        assert_eq!(before, ui.settings.hd_art);
        ui.settings.original_art = true;
        ui.perform(Action::Hd(Control::Open));
        assert!(ui.hd_import.prompt.is_none());
        let _ = std::fs::remove_dir_all(path);
    }
}
