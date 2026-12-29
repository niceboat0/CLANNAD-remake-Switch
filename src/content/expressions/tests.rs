use super::*;
use std::collections::HashSet;

#[test]
fn contours_and_expression_ids_are_unambiguous() {
    let poses: Vec<Pose> = serde_json::from_str(include_str!("../expressions.json")).unwrap();
    let mut ids = HashSet::new();
    assert_eq!(poses.len(), 28);
    for p in poses {
        let [width, height] = p.size;
        assert!(p.rect[2] > 0. && p.rect[3] > 0.);
        let check = |mask: &Mask| {
            assert!(!mask.is_empty());
            for contour in mask {
                assert!(contour.len() >= 2);
                assert!(contour.windows(2).all(|pair| pair[0][0] < pair[1][0]));
                assert!(
                    contour
                        .iter()
                        .all(|&[y, l, r]| y <= height && l < r && r <= width)
                );
            }
        };
        check(&p.mask);
        for path in std::iter::once(&p.base).chain(p.variants.iter().map(|v| &v.image)) {
            assert!(
                ids.insert(Path::new(path).file_stem().unwrap().to_owned()),
                "{path}"
            );
        }
        for v in p.variants {
            if let Some(m) = v.mask {
                check(&m);
            }
            if let Some(m) = v.detail {
                check(&m);
            }
            if let Some([l, t, r, b]) = v.overhang {
                assert!(l < r && t < b && r <= width && b <= height);
            }
        }
    }
    assert_eq!(ids.len(), 240);
}

#[test]
fn unrelated_pack_keeps_its_own_texture_and_layout() {
    let mut art = [Art {
        resource: "CGTK17",
        path: "/custom/july-09-v1/CGTK17.png",
        texture: 10,
        bytes: Some(b"own"),
        size: [800., 600.],
        sprite_rect: [0., 0., 800., 600.],
    }];
    assert!(Layers::bind(&mut art).unwrap().by_texture.is_empty());
    assert_eq!(art[0].size, [800., 600.]);
}

#[test]
#[ignore = "needs the local After chapter and the player's portrait files"]
fn all_local_portraits_keep_the_pose_and_show_the_expression() -> Result<()> {
    let root = Path::new("assets/tomoyo-after");
    let manifest: super::super::Manifest =
        serde_json::from_slice(&std::fs::read(root.join("layout.json"))?)?;
    let mut files = super::super::q98::load(&root.canonicalize()?, &manifest.art, true)?;
    let mut art = Vec::new();
    for a in manifest.art {
        if !["CGTM", "CGTK", "CGKN", "CGTO", "CGYU", "CGNY", "CGSU"]
            .iter()
            .any(|p| a.resource.starts_with(p))
        {
            continue;
        }
        let path = root.join(a.path);
        let data = files.remove(&a.resource).unwrap().data;
        art.push(Art {
            resource: Box::leak(a.resource.into_boxed_str()),
            texture: art.len() + 19,
            path: Box::leak(path.to_string_lossy().into_owned().into_boxed_str()),
            bytes: Some(data.leak()),
            size: a.size,
            sprite_rect: a.sprite_rect,
        });
    }
    assert_eq!(art.len(), 244);
    let layers = Layers::bind(&mut art)?;
    assert_eq!(layers.by_texture.len(), 212);
    let mut seen = HashSet::new();
    for a in &art {
        let id = a.resource;
        let rendered = layers.decode(a.texture, a.bytes.unwrap())?.into_rgba8();
        assert_eq!(
            a.size.map(|v| v * SCALE as f32),
            [rendered.width() as f32, rendered.height() as f32],
            "{id}"
        );
        let Some(layer) = layers.by_texture.get(&a.texture) else {
            continue;
        };
        let master = art
            .iter()
            .find(|m| std::ptr::eq(m.bytes.unwrap(), layer.body))
            .unwrap();
        assert_eq!(master.size, a.size, "{id}");
        assert_eq!(master.sprite_rect, a.sprite_rect, "{id}");
        let body = layers.body(layer.body)?;
        let bottom = layer
            .mask
            .iter()
            .chain(layer.detail.iter().flatten())
            .map(|c| c.last().unwrap()[0])
            .max()
            .unwrap();
        let start = (bottom * rendered.width() * 4) as usize;
        assert!(
            rendered.as_raw()[start..] == body.as_raw()[start..],
            "{id}: body changed"
        );
        let mut changed = 0;
        for (x, y, px) in rendered.enumerate_pixels().take(start / 4) {
            let base = body.get_pixel(x, y);
            if base != px {
                changed += 1;
            }
            if base[3] != px[3] {
                assert!(
                    layer
                        .overhang
                        .is_some_and(|[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y)),
                    "{id}: alpha changed at {x},{y}"
                );
            }
        }
        assert!(changed > 150, "{id}: missing face");
        use sha2::Digest;
        assert!(
            seen.insert((
                master.resource,
                sha2::Sha256::digest(&rendered.as_raw()[..start])
            )),
            "{id}: repeated face"
        );
    }
    for (id, source) in [("CGTK17", "CGTK17S"), ("CGTK13S", "CGTK13")] {
        let target = art.iter().find(|a| a.resource == id).unwrap();
        let face = art.iter().find(|a| a.resource == source).unwrap();
        assert!(std::ptr::eq(
            layers.by_texture[&target.texture].face,
            face.bytes.unwrap()
        ));
    }
    Ok(())
}
