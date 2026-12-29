//! Mandatory original typography. Independent of the optional original artwork mode.
use super::super::{
    KEY_PRESENTED_TEXTURE, TITLE_COPYRIGHT_TEXTURE, TITLE_RUBY_TEXTURE, TITLE_WORDMARK_TEXTURE,
};
use crate::audio::sources::Sources;
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, io::Read, path::Path};

include!("picture_list.rs");

const BRANDING: &[(usize, Picture)] = &[
    (
        KEY_PRESENTED_TEXTURE,
        picture!("SPSCKEY10", "SPSCKEY10", 0, 480, 141),
    ),
    (
        TITLE_WORDMARK_TEXTURE,
        picture!("STT_LB00", "STT_LB00", 0, 480, 110),
    ),
    (
        TITLE_RUBY_TEXTURE,
        picture!("STT_LB10", "STT_LB10", 0, 288, 56),
    ),
    (
        TITLE_COPYRIGHT_TEXTURE,
        picture!("STT_LB30", "STT_LB30", 0, 256, 32),
    ),
];

pub(crate) fn picture(texture: usize) -> Option<Picture> {
    if texture < 17 {
        return BRANDING
            .iter()
            .find(|(i, _)| *i == texture)
            .map(|(_, p)| *p);
    }
    let start = 17 + clannad_remake::assets::CHAPTER_ART.len() - OVERLAYS.len();
    OVERLAYS.get(texture.checked_sub(start)?).copied()
}

// Each staff roll has three layers in a single file. Import it only once.
pub(crate) fn paths() -> impl Iterator<Item = &'static str> {
    OVERLAYS
        .iter()
        .chain(BRANDING.iter().map(|(_, p)| p))
        .map(|p| p.path)
        .collect::<BTreeSet<_>>()
        .into_iter()
}

const MAX_FILE: u64 = 8 << 20;

pub(crate) fn verify(root: &Path) -> Result<()> {
    #[cfg(target_os = "horizon")]
    let root = root.join("art");
    for path in paths() {
        let file = root.join(path);
        let meta = file.metadata().with_context(|| format!("缺少 {path}"))?;
        ensure!(
            meta.is_file() && (9..=MAX_FILE).contains(&meta.len()),
            "原版图片无效 {path}"
        );
    }
    Ok(())
}

fn read_image(file: impl Read, p: Picture) -> Result<image::RgbaImage> {
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE && super::g00::size(&bytes)? == p.size,
        "原版图片尺寸无效"
    );
    super::g00::decode(&bytes, p.layer)
}

pub(crate) fn decode(sources: &Sources, p: Picture) -> Result<image::RgbaImage> {
    let root = sources
        .original_path
        .as_deref()
        .context("请选择原版游戏安装目录")?;
    #[cfg(target_os = "horizon")]
    let root = root.join("art");
    let file = std::fs::File::open(root.join(p.path)).with_context(|| p.path)?;
    read_image(file, p).with_context(|| format!("{} 图层 {}", p.path, p.layer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_pictures_have_stable_texture_slots_and_no_payload() {
        let art = clannad_remake::assets::CHAPTER_ART;
        assert_eq!(art.iter().filter(|a| a.bytes.is_none()).count(), 83);
        assert_eq!(paths().count(), 79);
        for item in art {
            if let Some(p) = picture(item.texture) {
                assert!(item.bytes.is_none());
                assert_eq!(item.resource, p.id);
                assert_eq!(item.path, p.path);
                assert_eq!(item.size, p.size.map(|v| v as f32));
            } else {
                assert!(item.bytes.is_some());
            }
        }
        assert_eq!(
            picture(KEY_PRESENTED_TEXTURE).unwrap().path,
            super::super::super::KEY_PRESENTED_ASSET
        );
        assert!(picture(11).is_none());
        assert!(picture(17 + art.len()).is_none());
    }

    #[test]
    fn original_pictures_reject_invalid_data() {
        let p = OVERLAYS[0];
        assert!(read_image(&b""[..], p).is_err());
        assert!(read_image(&[0, 1, 0, 1, 0][..], p).is_err());
    }

    #[test]
    #[ignore = "requires CLANNAD_ORIGINAL pointing to the player's installation"]
    fn decode_all_original_pictures() -> Result<()> {
        let root = std::path::PathBuf::from(std::env::var_os("CLANNAD_ORIGINAL").unwrap());
        verify(&root)?;
        for p in OVERLAYS.iter().chain(BRANDING.iter().map(|(_, p)| p)) {
            let image = read_image(std::fs::File::open(root.join(p.path))?, *p)?;
            assert_eq!(image.dimensions(), (p.size[0] as u32, p.size[1] as u32));
        }
        Ok(())
    }
}
