//! Declarative, work-local presentation. Packages can refer to resources and
//! change layout, never supply code, file paths, actions or unlock conditions.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

pub const FILE: &str = "presentation.json";
pub const ATLAS: &str = "ui/title.webp";
pub fn is_presentation_file(name: &str) -> bool {
    matches!(name, FILE | ATLAS | "scenes.json")
}
const MAX_BYTES: u64 = 512 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    schema: u32,
    #[serde(skip)]
    pub atlas: std::sync::Arc<image::RgbaImage>,
    pub title: Title,
    pub timeline: Timeline,
    pub gallery: Gallery,
    pub music: Music,
    pub bridge: Bridge,
    pub credits: Vec<Cue>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Title {
    pub background: String,
    pub labels: [String; 9],
    pub accent: [u8; 3],
    pub text: [u8; 3],
    pub axis: f32,
    pub logo_scale: f32,
    pub logo_offset_y: f32,
    pub menu_offset_y: f32,
    pub font_scale: f32,
    pub particles: u32,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Node {
    pub title: Option<String>,
    pub group: Option<String>,
    pub gap_after: Option<f32>,
    pub offset_y: f32,
    pub stack: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    pub heading: String,
    pub background: Option<String>,
    pub accent: [u8; 3],
    pub text: [u8; 4],
    pub focus: [u8; 4],
    pub card: [u8; 3],
    pub choice: [u8; 3],
    pub choice_focus: [u8; 3],
    pub card_width: f32,
    pub current_width: f32,
    pub gap: f32,
    pub choice_spacing: f32,
    pub font_scale: f32,
    pub stack_branches: bool,
    pub curved_links: bool,
    pub dashed_links: bool,
    pub nodes: BTreeMap<String, Node>,
    // Each list permutes just the listed scenes' slots. Other scenes stay put.
    pub order: Vec<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gallery {
    pub heading: String,
    pub empty: String,
    pub columns: usize,
    pub rows: usize,
    pub order: Vec<String>,
    pub panel: [u8; 4],
    pub ink: [u8; 4],
}

impl Gallery {
    pub fn page_size(&self) -> usize {
        self.columns * self.rows
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Music {
    pub heading: Option<String>,
    pub background: Option<String>,
    pub names: BTreeMap<String, String>,
    pub covers: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bridge {
    pub intro: [String; 2],
    pub title: [String; 2],
    pub resume: String,
    pub page_ms: u64,
    pub fade_ms: u64,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            intro: ["另一条时间线".into(), "朋也与智代的故事，仍在继续。".into()],
            title: ["智代 After".into(), "It's a Wonderful Life".into()],
            resume: "要从上次离开的地方继续吗？".into(),
            page_ms: 4500,
            fade_ms: 850,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    pub frames: Vec<String>,
    pub frame_ms: Option<u64>,
}

fn caption(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= limit && !s.chars().any(char::is_control)
}

impl Presentation {
    // The main-story ending only needs text and timing, never the title texture.
    pub fn read_config(root: &Path) -> Result<Self> {
        let path = root.join(FILE);
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= MAX_BYTES,
            "篇章界面配置文件无效或过大"
        );
        let data: Self =
            serde_json::from_slice(&fs::read(path)?).context("篇章界面配置格式错误")?;
        data.validate()?;
        Ok(data)
    }

    pub fn read(root: &Path) -> Result<Self> {
        let mut data = Self::read_config(root)?;
        use image::ImageDecoder;
        let atlas = root.join(ATLAS);
        let meta = atlas.symlink_metadata()?;
        ensure!(
            meta.is_file()
                && meta.len() <= 4 << 20
                && atlas.canonicalize()?.starts_with(root.canonicalize()?),
            "篇章图集无效"
        );
        let decoder =
            image::codecs::webp::WebPDecoder::new(std::io::BufReader::new(fs::File::open(atlas)?))?;
        let (w, h) = decoder.dimensions();
        ensure!(
            (512..=4096).contains(&w) && h.checked_mul(2) == Some(w) && !decoder.has_animation(),
            "篇章图集应为 2:1 静态 WebP"
        );
        data.atlas = std::sync::Arc::new(image::DynamicImage::from_decoder(decoder)?.into_rgba8());
        Ok(data)
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.schema == 1, "当前游戏不支持此篇章界面版本");
        let t = &self.title;
        ensure!(
            (0.35..=0.74).contains(&t.axis)
                && (0.65..=1.05).contains(&t.logo_scale)
                && (-20.0..=20.).contains(&t.logo_offset_y)
                && (-20.0..=20.).contains(&t.menu_offset_y)
                && (0.75..=1.25).contains(&t.font_scale)
                && t.particles <= 120
                && t.labels.iter().all(|s| caption(s, 16)),
            "篇章首页布局或菜单无效"
        );
        let m = &self.timeline;
        ensure!(
            caption(&m.heading, 16)
                && (136.0..=248.).contains(&m.card_width)
                && (136.0..=264.).contains(&m.current_width)
                && (34.0..=180.).contains(&m.gap)
                && (102.0..=120.).contains(&m.choice_spacing)
                && (0.75..=1.25).contains(&m.font_scale)
                && m.nodes
                    .values()
                    .all(|n| n.title.as_deref().is_none_or(|s| caption(s, 80))
                        && n.group.as_deref().is_none_or(|s| caption(s, 14))
                        && n.gap_after.is_none_or(|g| (34.0..=400.).contains(&g))
                        && (-32.0..=32.).contains(&n.offset_y)),
            "时间线样式或节点设置无效"
        );
        let mut unique = HashSet::new();
        ensure!(
            m.order
                .iter()
                .all(|list| list.len() >= 2 && list.iter().all(|id| unique.insert(id))),
            "时间线排列包含重复节点或空分组"
        );
        let g = &self.gallery;
        ensure!(
            (1..=5).contains(&g.columns)
                && (1..=4).contains(&g.rows)
                && caption(&g.heading, 28)
                && caption(&g.empty, 30)
                && g.order.iter().collect::<HashSet<_>>().len() == g.order.len()
                && self.music.heading.as_deref().is_none_or(|s| caption(s, 16))
                && self.music.names.values().all(|s| caption(s, 60)),
            "篇章鉴赏页设置无效"
        );
        let b = &self.bridge;
        ensure!(
            (1500..=20000).contains(&b.page_ms)
                && (1..=b.page_ms / 2).contains(&b.fade_ms)
                && b.intro.iter().chain(&b.title).all(|s| caption(s, 48))
                && caption(&b.resume, 48),
            "篇章过场设置无效"
        );
        {
            let cues = &self.credits;
            ensure!(
                (1..=256).contains(&cues.len())
                    && cues.iter().all(|c| c.start_ms < c.end_ms
                        && c.end_ms <= 600_000
                        && (1..=c.end_ms - c.start_ms).contains(&c.fade_in_ms)
                        && (1..=30_000).contains(&c.fade_out_ms)
                        && (1..=120).contains(&c.frames.len())
                        && c.frame_ms
                            .map_or(c.frames.len() == 1, |ms| (16..=60_000).contains(&ms))),
                "篇章片尾时间或帧设置无效"
            );
        }
        Ok(())
    }

    pub fn check_references(
        &self,
        layout: &serde_json::Value,
        scenes: &serde_json::Value,
    ) -> Result<()> {
        let art: HashSet<_> = layout["art"]
            .as_array()
            .context("缺少美术目录")?
            .iter()
            .filter_map(|a| a["resource"].as_str())
            .collect();
        for id in std::iter::once(&self.title.background)
            .chain(self.timeline.background.iter())
            .chain(self.music.background.iter())
            .chain(self.music.covers.values())
            .chain(self.gallery.order.iter())
            .chain(self.credits.iter().flat_map(|cue| &cue.frames))
        {
            ensure!(art.contains(id.as_str()), "篇章界面引用了不存在的图片 {id}");
        }
        for id in self.music.names.keys().chain(self.music.covers.keys()) {
            ensure!(
                layout["music"].get(id).is_some(),
                "篇章界面引用了不存在的曲目 {id}"
            );
        }
        let ids: HashSet<_> = scenes["scenes"]
            .as_array()
            .context("缺少时间线目录")?
            .iter()
            .filter_map(|s| s["entry_message"].as_str())
            .collect();
        for id in self
            .timeline
            .nodes
            .keys()
            .chain(self.timeline.order.iter().flatten())
        {
            ensure!(ids.contains(id.as_str()), "篇章界面引用了不存在的场景 {id}");
        }
        Ok(())
    }
}
