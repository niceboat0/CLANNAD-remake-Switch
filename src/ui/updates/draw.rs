use super::{Control, Installed, Kind, Pane, Ui, installed, newer, updates};
use crate::fonts::FontTarget;
use crate::ui::{
    Action, Button, Frame, Rect, TextStyle,
    confirm::{
        Layout,
        paper::{Paper, label_at},
    },
    contains,
    settings_design::{ACCENT, INK, MUTED, color, line, rounded_all_corners as rounded},
};
use glyphon::Weight;

pub(super) const ENTRY: Rect = [788., 624., 184., 38.];
const SCREEN: Rect = [0., 0., 1280., 720.];

fn stamp(day: u32) -> String {
    format!("{}.{:02}.{:02}", day / 10000, day / 100 % 100, day % 100)
}
fn refresh_icon(f: &mut Frame, x: f32, y: f32) {
    let tint = color([40, 99, 76], 1.);
    for s in [-1., 1.] {
        let point = |a: f32, b: f32| [x + s * a, y + s * b];
        for i in 0..10 {
            let angle = |i: i32| {
                let a = 0.12 + i as f32 * 0.253;
                point(7. * a.cos(), 7. * a.sin())
            };
            line(f, angle(i), angle(i + 1), tint);
        }
        line(f, point(-6., 8.), point(-6., 3.), tint);
        line(f, point(-6., 3.), point(-1., 3.), tint);
    }
}

impl Ui {
    fn update_button(&mut self, rect: Rect, control: Control) {
        self.buttons.push(Button {
            rect,
            action: Action::Update(control),
        });
    }
    fn update_selected(&self, rect: Rect, control: Control) -> bool {
        if self.menu.keyboard {
            self.updates.focus == Some(control)
        } else {
            contains(rect, self.update_pointer(self.cursor))
        }
    }

    pub(in crate::ui) fn draw_update_entry(&mut self, f: &mut Frame) {
        let (_, _, lift) = self.settings_hover_style(ENTRY);
        if self.updates.open() || contains(ENTRY, self.update_pointer(self.cursor)) {
            rounded(f, ENTRY, color([250, 255, 240], 0.46), 6., 0.);
        }
        refresh_icon(f, 808., 643. - lift);
        f.text(
            "check_updates",
            "检查更新",
            [825., 631. - lift, 78., 26.],
            16.,
            INK,
        );
        f.text(
            "current_version",
            format!("v{}", updates::VERSION),
            [905., 633. - lift, 62., 23.],
            14.,
            MUTED,
        );
        self.update_button(ENTRY, Control::Check);
    }

    pub(in crate::ui) fn draw_update_overlay(&mut self, f: &mut Frame) {
        let Some(pane) = self.updates.pane else {
            return;
        };
        self.buttons.clear();
        self.panel.sliders.clear();
        f.begin_overlay();
        let start = (f.quads.len(), f.text.len());
        self.update_button(SCREEN, Control::Close);
        match pane {
            Pane::Menu => self.draw_update_menu(f),
            Pane::Detail(kind) => self.draw_update_detail(f, kind),
            Pane::Content => self.draw_update_content(f),
            Pane::Expansions => self.draw_update_expansions(f),
        }
        if !self.settings.no_window_animation
            && let Some(since) = self.updates.opened
        {
            let t = (since.elapsed().as_secs_f32() / 0.18).min(1.);
            let alpha = 1. - (1. - t).powi(3);
            for quad in &mut f.quads[start.0..] {
                quad.tint[3] *= alpha;
                quad.bottom_tint[3] *= alpha;
            }
            for text in &mut f.text[start.1..] {
                text.color[3] = (text.color[3] as f32 * alpha) as u8;
            }
        }
    }

    fn draw_update_menu(&mut self, f: &mut Frame) {
        let busy = self.updates.request.is_some();
        let failed = self.updates.failed;
        let rows = self.updates.catalogue.len()
            + usize::from(!self.updates.catalogue.contains_key(&Kind::Game))
            + 2
            + usize::from(busy || failed);
        let h = 12. + 45. * rows as f32;
        let y = 610. - h;
        let bounds = [605., y, 370., h];
        self.buttons.push(Button {
            rect: bounds,
            action: Action::Ignore,
        });
        rounded(
            f,
            [602., y - 1., 376., h + 7.],
            color([20, 75, 50], 0.10),
            14.,
            0.,
        );
        rounded(f, bounds, color([255, 254, 248], 1.), 12., 0.);
        f.quads.last_mut().unwrap().bottom_tint = color([236, 248, 238], 1.);
        rounded(f, bounds, color([152, 198, 173], 1.), 12., 1.);
        for i in 0..7 {
            let size = (7 - i) as f32;
            f.rect(
                [880. - size, 609. + i as f32, size * 2., 1.1],
                color([236, 248, 238], 1.),
            );
        }
        let mut top = y + 6.;
        if !self.updates.catalogue.contains_key(&Kind::Game) {
            f.text(
                "update_local",
                format!("Switch 版 v{}　·　独立发布", updates::VERSION),
                [627., top + 11., 325., 25.],
                15.,
                INK,
            );
            top += 45.;
        }
        for kind in Kind::ALL {
            let Some(item) = self.updates.catalogue.get(&kind) else {
                continue;
            };
            let need = newer(kind, item);
            let status = if need {
                format!(
                    "可更新至 {}",
                    item.pack_date()
                        .map(stamp)
                        .unwrap_or_else(|| item.tag.clone())
                )
            } else if kind == Kind::Game {
                if item.tag == format!("v{}", updates::VERSION) {
                    "已是最新版本"
                } else {
                    "本地版本较新"
                }
                .to_string()
            } else {
                match installed(kind) {
                    Installed::Missing => "未安装".to_string(),
                    Installed::Undated => "已安装 · 版本未知".to_string(),
                    Installed::Dated(date) => format!("已安装 {}", stamp(date)),
                }
            };
            let rect = [621., top, 338., 45.];
            let action = Control::Details(kind);
            if top > y + 6. {
                f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
            }
            if self.update_selected(rect, action) {
                rounded(f, rect, color([60, 145, 103], 0.10), 5., 0.)
            }
            f.text(
                format!("update_name_{kind:?}"),
                kind.label(),
                [627., top + 11., 142., 25.],
                15.,
                INK,
            );
            f.styled_text(
                format!("update_status_{kind:?}"),
                status,
                [764., top + 12., 167., 23.],
                14.,
                if need { ACCENT } else { MUTED },
                TextStyle {
                    right_aligned: true,
                    weight: if need {
                        Weight::SEMIBOLD
                    } else {
                        Weight::NORMAL
                    },
                    ..Default::default()
                },
            );
            for s in [-1., 1.] {
                line(
                    f,
                    [948., top + 22.],
                    [943., top + 22. + s * 5.],
                    color([57, 110, 84], 0.9),
                );
            }
            self.update_button(rect, action);
            top += 45.;
        }
        {
            if top > y + 6. {
                f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
            }
            let rect = [621., top, 338., 45.];
            let action = Control::Content;
            if self.update_selected(rect, action) {
                rounded(f, rect, color([60, 145, 103], 0.10), 5., 0.)
            }
            f.text(
                "update_name_content",
                "内容包",
                [627., top + 11., 142., 25.],
                15.,
                INK,
            );
            let (revision, _) = updates::installed_content();
            let status = if revision > 0 {
                format!("已安装 · 修订 #{revision}")
            } else {
                "离线安装".to_string()
            };
            f.styled_text(
                "update_status_content",
                status,
                [764., top + 12., 167., 23.],
                14.,
                MUTED,
                TextStyle {
                    right_aligned: true,
                    ..Default::default()
                },
            );
            for s in [-1., 1.] {
                line(
                    f,
                    [948., top + 22.],
                    [943., top + 22. + s * 5.],
                    color([57, 110, 84], 0.9),
                );
            }
            self.update_button(rect, action);
            top += 45.;
        }
        {
            if top > y + 6. {
                f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
            }
            let rect = [621., top, 338., 45.];
            let action = Control::Expansions;
            if self.update_selected(rect, action) {
                rounded(f, rect, color([60, 145, 103], 0.10), 5., 0.)
            }
            f.text(
                "update_name_expansions",
                "追加篇章",
                [627., top + 11., 142., 25.],
                15.,
                INK,
            );
            let status = match updates::installed_tomoyo_revision() {
                Some(0) => "已安装 · 开发目录".to_string(),
                Some(revision) => format!("已安装 · 修订 #{revision}"),
                None => "离线安装".to_string(),
            };
            f.styled_text(
                "update_status_expansions",
                status,
                [764., top + 12., 167., 23.],
                14.,
                MUTED,
                TextStyle {
                    right_aligned: true,
                    ..Default::default()
                },
            );
            for s in [-1., 1.] {
                line(
                    f,
                    [948., top + 22.],
                    [943., top + 22. + s * 5.],
                    color([57, 110, 84], 0.9),
                );
            }
            self.update_button(rect, action);
            top += 45.;
        }
        if busy || failed {
            if top > y + 6. {
                f.rect([621., top, 338., 1.], color([40, 108, 83], 0.16));
            }
            f.text(
                "update_message",
                if busy {
                    "正在读取 SD 卡版本清单…"
                } else {
                    "请检查游戏目录下的 updates.json。"
                },
                [627., top + 12., 265., 25.],
                14.,
                MUTED,
            );
            if failed {
                let rect = [887., top + 4., 67., 36.];
                if self.update_selected(rect, Control::Check) {
                    rounded(f, rect, color([60, 145, 103], 0.1), 6., 0.)
                }
                f.text(
                    "update_retry",
                    "重试",
                    [913., top + 12., 42., 25.],
                    15.,
                    ACCENT,
                );
                self.update_button(rect, Control::Check);
            }
        }
    }

    fn draw_update_detail(&mut self, f: &mut Frame, kind: Kind) {
        let item = &self.updates.catalogue[&kind];
        let need = newer(kind, item);
        let title = if kind == Kind::Game {
            format!(
                "{} {}",
                if need {
                    "发现新版本"
                } else {
                    "更新记录"
                },
                item.tag
            )
        } else {
            kind.label().into()
        };
        let current = if kind == Kind::Game {
            format!("当前版本 v{}　·　", updates::VERSION)
        } else {
            match installed(kind) {
                Installed::Dated(date) => format!("当前版本 {}　·　", stamp(date)),
                Installed::Undated => "已安装 · 版本未知　·　".into(),
                Installed::Missing => String::new(),
            }
        };
        let info = format!("{current}{} 发布", item.published_at);
        let notes = if kind != Kind::Game {
            vec![format!("本版共 {} 个 ZIP 文件，合计约 {:.1} GB。",item.parts,item.bytes as f64/1e9),
              "在电脑上解压同一版本的全部分包，将 art-upscaled 文件夹合并到 SD 卡的 switch/clannad-remake/assets 目录，重启后在「素材清晰度」中选择高清。".into(),
              "高清素材为可选内容，使用标准画质即可正常游玩。".into()]
        } else if item.notes.is_empty() {
            vec!["请在电脑上查看项目的 Switch 构建说明。".into()]
        } else {
            item.notes.clone()
        };
        let dy = 30.;
        let paper = Paper::new(false);
        let layout = Layout {
            card: [365., 170. + dy, 550., 380. - 2. * dy],
            cancel: [487., 482. + dy, 146., 42.],
            accept: [649., 482. + dy, 146., 42.],
        };
        f.rect(SCREEN, color([18, 36, 30], 0.34));
        paper.draw(f, &layout);
        self.buttons.push(Button {
            rect: layout.card,
            action: Action::Ignore,
        });
        let close = [861., 185. + dy, 36., 36.];
        if self.update_selected(close, Control::Close) {
            rounded(f, close, color(paper.accent, 0.10), 18., 0.);
        }
        for s in [-1., 1.] {
            line(
                f,
                [873., 203. + dy + s * 6.],
                [885., 203. + dy - s * 6.],
                color(paper.muted, 1.),
            )
        }
        self.update_button(close, Control::Close);
        label_at(
            f,
            "update_subject",
            title,
            [402., 194. + dy, 476., 43.],
            27.,
            paper.ink,
            true,
        );
        label_at(
            f,
            "update_date",
            info,
            [393., 243. + dy, 494., 26.],
            15.,
            paper.muted,
            false,
        );
        self.draw_update_notes(f, &notes, layout.card[1]);
    }

    fn expansion_button(
        &mut self,
        f: &mut Frame,
        rect: Rect,
        id: &str,
        label: &str,
        control: Control,
    ) {
        let selected = self.update_selected(rect, control);
        rounded(
            f,
            rect,
            color(
                if selected {
                    [60, 145, 103]
                } else {
                    [39, 100, 86]
                },
                if selected { 0.20 } else { 0.08 },
            ),
            22.,
            0.,
        );
        if selected {
            rounded(f, rect, color([39, 100, 86], 0.55), 22., 1.2);
        }
        let ink = if selected {
            [ACCENT[0], ACCENT[1], ACCENT[2]]
        } else {
            [INK[0], INK[1], INK[2]]
        };
        label_at(
            f,
            id,
            label,
            [rect[0], rect[1] + 9., rect[2], 26.],
            16.,
            ink,
            selected,
        );
        self.update_button(rect, control);
    }

    fn draw_update_content(&mut self, f: &mut Frame) {
        let paper = Paper::new(false);
        let layout = Layout {
            card: [340., 140., 600., 440.],
            cancel: [470., 500., 146., 42.],
            accept: [664., 500., 146., 42.],
        };
        f.rect(SCREEN, color([18, 36, 30], 0.34));
        paper.draw(f, &layout);
        self.buttons.push(Button {
            rect: layout.card,
            action: Action::Ignore,
        });
        let close = [868., 162., 36., 36.];
        if self.update_selected(close, Control::Close) {
            rounded(f, close, color(paper.accent, 0.10), 18., 0.);
        }
        for s in [-1., 1.] {
            line(
                f,
                [880., 180. + s * 6.],
                [892., 180. - s * 6.],
                color(paper.muted, 1.),
            )
        }
        self.update_button(close, Control::Close);
        label_at(
            f,
            "content_title",
            "内容包 · 离线安装",
            [382., 164., 470., 43.],
            27.,
            paper.ink,
            true,
        );
        let busy = self.updates.content.request.is_some();
        let (revision, entries) = updates::installed_content();
        let status = if revision > 0 {
            format!("当前：已安装修订 #{revision}（{entries} 项资源）")
        } else {
            "当前：未安装内容包".to_string()
        };
        label_at(
            f,
            "content_status",
            &status,
            [382., 216., 500., 26.],
            16.,
            paper.muted,
            false,
        );
        let mut lines: Vec<String> = vec![
            "1. 将 v2 内容包 ZIP 复制到 SD 卡的".into(),
            "   switch/clannad-remake/import/content/。".into(),
            "2. 点击安装；美术与界面立即生效，剧情与".into(),
            "   演出在回到标题页后切换，旧档不兼容会被拦截。".into(),
            "3. 多个 ZIP 按修订号从旧到新合并安装；".into(),
            "   单组失败会自动回滚并提示，可清理后重试。".into(),
        ];
        if self.updates.content.zips.is_empty() {
            lines.push("未在 import/content 目录找到 ZIP 文件。".into());
        } else {
            let names: Vec<String> = self
                .updates
                .content
                .zips
                .iter()
                .filter_map(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .collect();
            let shown = if names.len() > 2 {
                format!("{}、{} 等 {} 个", names[0], names[1], names.len())
            } else {
                names.join("、")
            };
            lines.push(format!("发现 {} 个 ZIP：{shown}", names.len()));
        }
        if busy {
            lines.push("正在安装内容包，请稍候…".into());
        } else if let Some(message) = &self.updates.content.message {
            lines.push(message.clone());
        }
        let mut y = 252.;
        for (i, line) in lines.iter().enumerate() {
            if y > 472. {
                break;
            }
            let height = crate::ui::text::lines(line, 516., 15.) as f32 * 22.;
            f.text(
                format!("content_note_{i}"),
                line,
                [382., y, 516., height],
                15.,
                [48, 77, 76, 255],
            );
            y += height;
        }
        if !busy {
            self.expansion_button(
                f,
                [382., 494., 244., 44.],
                "content_install",
                "安装 SD 卡内容包",
                Control::InstallContent,
            );
        }
        self.expansion_button(
            f,
            [786., 494., 122., 44.],
            "content_close",
            "关闭",
            Control::Close,
        );
    }

    fn draw_update_expansions(&mut self, f: &mut Frame) {
        let paper = Paper::new(false);
        let layout = Layout {
            card: [340., 140., 600., 440.],
            cancel: [470., 500., 146., 42.],
            accept: [664., 500., 146., 42.],
        };
        f.rect(SCREEN, color([18, 36, 30], 0.34));
        paper.draw(f, &layout);
        self.buttons.push(Button {
            rect: layout.card,
            action: Action::Ignore,
        });
        let close = [868., 162., 36., 36.];
        if self.update_selected(close, Control::Close) {
            rounded(f, close, color(paper.accent, 0.10), 18., 0.);
        }
        for s in [-1., 1.] {
            line(
                f,
                [880., 180. + s * 6.],
                [892., 180. - s * 6.],
                color(paper.muted, 1.),
            )
        }
        self.update_button(close, Control::Close);
        label_at(
            f,
            "expansion_title",
            "追加篇章 · 智代 After",
            [382., 164., 470., 43.],
            27.,
            paper.ink,
            true,
        );
        let busy = self.updates.expansion.request.is_some();
        let status = match self.updates.expansion.installed {
            Some(0) => "当前：已从开发目录载入".to_string(),
            Some(revision) => format!("当前：已安装修订 #{revision}"),
            None => "当前：未安装篇章包".to_string(),
        };
        label_at(
            f,
            "expansion_status",
            &status,
            [382., 216., 500., 26.],
            16.,
            paper.muted,
            false,
        );
        let mut lines: Vec<String> = vec![
            "《智代 After》的篇章包与原版资源均从 SD 卡离线安装。".into(),
            "1. 将篇章 ZIP（完整包，可选差分）复制到 SD 卡的".into(),
            "   switch/clannad-remake/import/expansions/".into(),
            "2. 将原版安装目录（含 SEEN.TXT）复制到 SD 卡的".into(),
            "   switch/clannad-remake/original-tomoyo/".into(),
            "3. 点击“安装 SD 卡篇章包”；完成后通关本篇智代线，".into(),
            "   在「特别收录」中导入原版资源即可进入。".into(),
        ];
        if self.updates.expansion.zips.is_empty() {
            lines.push("未在 import/expansions 目录找到 ZIP 文件。".into());
        } else {
            let names: Vec<String> = self
                .updates
                .expansion
                .zips
                .iter()
                .filter_map(|path| path.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect();
            lines.push(format!("发现 {} 个 ZIP：{}", names.len(), names.join("、")));
        }
        if busy {
            lines.push("正在安装篇章包，请稍候…".into());
        } else if let Some(message) = &self.updates.expansion.message {
            lines.push(message.clone());
        }
        let mut y = 252.;
        for (i, line) in lines.iter().enumerate() {
            if y > 472. {
                break;
            }
            let height = crate::ui::text::lines(line, 516., 15.) as f32 * 22.;
            f.text(
                format!("expansion_note_{i}"),
                line,
                [382., y, 516., height],
                15.,
                [48, 77, 76, 255],
            );
            y += height;
        }
        if !busy {
            self.expansion_button(
                f,
                [382., 494., 244., 44.],
                "expansion_install",
                "安装 SD 卡篇章包",
                Control::InstallExpansion,
            );
        }
        if !busy && self.updates.expansion.installed.is_some() && !self.book.linked {
            self.expansion_button(
                f,
                [640., 494., 132., 44.],
                "expansion_remove",
                "移除篇章",
                Control::RemoveExpansion,
            );
        }
        self.expansion_button(
            f,
            [786., 494., 122., 44.],
            "expansion_close",
            "关闭",
            Control::Close,
        );
    }

    fn draw_update_notes(&mut self, f: &mut Frame, notes: &[String], card_top: f32) {
        let track = [873., card_top + 112., 20., 158.];
        self.updates.track = track;
        let size = 16. * f.fonts.size_scale(FontTarget::Ui);
        let clip = [400., track[1], 472., track[3]];
        let heights: Vec<_> = notes
            .iter()
            .map(|s| crate::ui::text::lines(s, 444., size) as f32 * size * 1.5)
            .collect();
        let height = heights.iter().sum::<f32>() + 9. * notes.len().saturating_sub(1) as f32;
        let max = (height - clip[3]).max(0.);
        self.updates.max_offset = max;
        self.updates.offset = self.updates.offset.min(max);
        let mut y = clip[1] - self.updates.offset;
        for (i, (note, h)) in notes.iter().zip(heights).enumerate() {
            if y + h > clip[1] && y < clip[1] + clip[3] {
                if y + 9. >= clip[1] && y + 16. < clip[1] + clip[3] {
                    f.rect([406., y + 9., 6., 6.], color([90, 155, 137], 1.));
                    let q = f.quads.last_mut().unwrap();
                    q.pivot = [409., y + 12.];
                    q.rotation = std::f32::consts::FRAC_PI_4;
                }
                f.text(
                    format!("update_note_{i}"),
                    note,
                    [423., y, 444., h + 1.],
                    size,
                    [48, 77, 76, 255],
                );
                let text = f.text.last_mut().unwrap();
                text.clip = Some(clip);
                text.font_size_is_final = true;
            }
            y += h + 9.;
        }
        if max > 0. {
            let thumb = (clip[3] * clip[3] / height).max(15.);
            rounded(
                f,
                [881., clip[1], 5., clip[3]],
                color([39, 100, 86], 0.09),
                2.5,
                0.,
            );
            rounded(
                f,
                [
                    881.,
                    clip[1] + (clip[3] - thumb) * self.updates.offset / max,
                    5.,
                    thumb,
                ],
                color([118, 173, 159], 1.),
                2.5,
                0.,
            );
        }
    }
}
