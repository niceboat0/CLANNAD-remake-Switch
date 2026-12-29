//! Localized text formerly baked into the original ending caption bitmaps.
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
pub struct Caption {
    pub chinese: String,
    pub japanese: String,
    #[serde(default)]
    pub color: [u8; 3],
    #[serde(default)]
    pub preserve_on_scene: bool,
    #[serde(default)]
    split_at: Option<[usize; 2]>,
    #[serde(default)]
    second_part: bool,
}

impl Caption {
    fn segment(&self, text: String, japanese: bool) -> String {
        let Some(at) = self.split_at else { return text };
        let n = at[japanese as usize];
        if self.second_part {
            text.chars().skip(n).collect()
        } else {
            text.chars().take(n).collect()
        }
    }
}

pub fn get(resource: &str) -> Option<&'static Caption> {
    if let Some(book) = crate::content::active() {return book.captions.get(resource);}
    static BASE: LazyLock<HashMap<String, Caption>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../assets/story/native-captions.json"))
            .expect("localized ending captions")
    });
    static DYNAMIC: LazyLock<std::sync::RwLock<(u64, bool, &'static HashMap<String, Caption>)>> =
        LazyLock::new(|| std::sync::RwLock::new((0, false, &BASE)));
    let epoch = crate::overlay::ui_generation(&clannad_update::WorkId::Main);
    let has_db = crate::local_content::installed().is_some();
    {
        let guard = DYNAMIC.read().unwrap();
        if guard.0 == epoch && guard.1 == has_db {
            return guard.2.get(resource);
        }
    }
    let mut guard = DYNAMIC.write().unwrap();
    if guard.0 != epoch || guard.1 != has_db {
        let raw: HashMap<String, Caption> = crate::overlay::text(
            &clannad_update::WorkId::Main,
            "assets/story/native-captions.json",
        )
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| {
            serde_json::from_str(include_str!("../assets/story/native-captions.json"))
                .expect("localized ending captions")
        });
        let map = if let Some(db) = crate::local_content::installed() {
            raw.into_iter()
                .map(|(key, c)| {
                    let chinese = db
                        .resolve(&c.chinese, false)
                        .unwrap_or_else(|_| c.chinese.clone());
                    let japanese = db
                        .resolve(&c.japanese, true)
                        .unwrap_or_else(|_| c.japanese.clone());
                    (
                        key,
                        Caption {
                            chinese: c.segment(chinese, false),
                            japanese: c.segment(japanese, true),
                            split_at: None,
                            second_part: false,
                            color: c.color,
                            preserve_on_scene: c.preserve_on_scene,
                        },
                    )
                })
                .collect()
        } else {
            raw
        };
        guard.0 = epoch;
        guard.1 = has_db;
        guard.2 = Box::leak(Box::new(map));
    }
    guard.2.get(resource)
}

/// Six authored album titles share one photograph and jewel-case texture.
#[derive(Deserialize)]
pub struct AlbumCover {
    pub chinese: String,
    pub japanese: String,
    #[serde(default)]
    pub red_prefix_chinese: String,
    #[serde(default)]
    pub red_prefix_japanese: String,
    #[serde(default)]
    pub blue_backdrop: bool,
    #[serde(default)]
    pub pale_backdrop: bool,
    #[serde(default)]
    pub baked_text: bool,
}

pub fn album_cover(resource: &str) -> Option<&'static AlbumCover> {
    if !resource
        .get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("FGCD"))
    {
        return None;
    }
    static COVERS_BASE: LazyLock<HashMap<String, AlbumCover>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../assets/story/album-covers.json"))
            .expect("localized album titles")
    });
    static COVERS_DYN: LazyLock<std::sync::RwLock<(u64, &'static HashMap<String, AlbumCover>)>> =
        LazyLock::new(|| std::sync::RwLock::new((0, &COVERS_BASE)));
    let epoch = crate::overlay::ui_generation(&clannad_update::WorkId::Main);
    {
        let guard = COVERS_DYN.read().unwrap();
        if guard.0 == epoch {
            return guard.1.get(&resource.to_ascii_uppercase());
        }
    }
    let mut guard = COVERS_DYN.write().unwrap();
    if guard.0 != epoch {
        let map: &'static HashMap<String, AlbumCover> = crate::overlay::text(
            &clannad_update::WorkId::Main,
            "assets/story/album-covers.json",
        )
        .and_then(|s| serde_json::from_str::<HashMap<String, AlbumCover>>(&s).ok())
        .map(|m| Box::leak(Box::new(m)) as &'static _)
        .unwrap_or(&COVERS_BASE);
        guard.0 = epoch;
        guard.1 = map;
    }
    guard.1.get(&resource.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    #[test]
    fn after36_delivered_album_uses_approved_cover_with_printed_english_title() {
        let art = crate::assets::art("FGCD07").unwrap();
        let shared = crate::assets::art("FGCD01_ZH").unwrap();
        assert_eq!(art.path, "assets/art/after36/FGCD07.png");
        assert_ne!((art.path, art.texture), (shared.path, shared.texture));
        let caption = super::album_cover("fgcd07").unwrap();
        assert_eq!(caption.chinese, "Love & Spanner");
        assert_eq!(caption.japanese, caption.chinese);
        assert!(caption.pale_backdrop);
        assert!(caption.baked_text);
        assert!(!caption.blue_backdrop);
        assert!(caption.red_prefix_chinese.is_empty());
    }
    #[test]
    fn after34_album_aliases_keep_six_titles_in_one_image_and_texture() {
        let first = crate::assets::art("FGCD01_ZH").unwrap();
        let mut chinese = std::collections::HashSet::new();
        let mut japanese = std::collections::HashSet::new();
        for number in 1..=6 {
            let id = format!("FGCD{number:02}_ZH");
            let art = crate::assets::art(&id).unwrap();
            assert_eq!(art.path, first.path);
            assert_eq!(art.texture, first.texture);
            assert!(std::ptr::eq(art.bytes.unwrap().as_ptr(), first.bytes.unwrap().as_ptr()));
            let caption = super::album_cover(&id).unwrap();
            assert!(!caption.baked_text);
            assert!(chinese.insert(caption.chinese.as_str()));
            assert!(japanese.insert(caption.japanese.as_str()));
            assert!(caption.chinese.starts_with(&caption.red_prefix_chinese));
            assert!(caption.japanese.starts_with(&caption.red_prefix_japanese));
            assert_eq!(caption.blue_backdrop, number == 6);
        }
        assert!(super::album_cover("BG048").is_none());
        assert!(super::album_cover("FGCD07_ZH").is_none());
    }
}
