//! Dialogue portraits use the same pose for every expression in a costume.
//! Only blend at texture upload time. Keep the original ID, path and bytes for
//! script lookup and save files, even for a chapter shipping only one variant.
use super::q98::SCALE;
use crate::assets::Art;
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, RgbaImage};
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
};

// Each contour is a sequence of [y, left, right] in the pose's pixel space.
// Separate contours can leave e.g. the bridge of the glasses untouched.
type Mask = Vec<Vec<[u32; 3]>>;

// Contours are polygon vertices in the source canvas. Both the pose and
// the expression are sampled at 2x, while the on-stage rectangle stays at 1x.
fn scaled(mut mask: Mask) -> Mask {
    for point in mask.iter_mut().flatten() {
        *point = point.map(|v| v * SCALE);
    }
    mask
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pose {
    base: String,
    size: [u32; 2],
    rect: [f32; 4],
    mask: Mask,
    variants: Vec<Variant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    image: String,
    source: Option<String>,
    mask: Option<Mask>,
    // Similarity transform from the pose to a differently framed face.
    transform: Option<[f32; 4]>,
    // Retain a local detail (e.g. blush) on top of a shared expression.
    detail: Option<Mask>,
    overhang: Option<[u32; 4]>,
}

struct Layer {
    body: &'static [u8],
    face: &'static [u8],
    mask: Arc<Mask>,
    transform: Option<[f32; 4]>,
    detail: Option<Mask>,
    overhang: Option<[u32; 4]>,
}

#[derive(Default)]
pub(super) struct Layers {
    by_texture: HashMap<usize, Layer>,
    // Share recent poses between the scene and the timeline worker. A full
    // decoded cast would otherwise retain hundreds of MB after the scene ends.
    bodies: Mutex<Vec<(&'static [u8], Arc<RgbaImage>)>>,
}

impl Layers {
    pub(super) fn bind(art: &mut [Art]) -> Result<Self> {
        let poses: Vec<Pose> = serde_json::from_str(include_str!("expressions.json"))?;
        let mut layers = Self::default();
        let files: HashMap<_, _> = art
            .iter()
            .map(|a| {
                (
                    Path::new(a.path).to_owned(),
                    crate::asset_data::resolve(a.bytes.expect("indexed local artwork")),
                )
            })
            .collect();
        let read = |root: &Path, relative: &str| -> Result<&'static [u8]> {
            files
                .get(&root.join(relative))
                .copied()
                .with_context(|| format!("Missing expression artwork {relative}"))
        };
        let mut entries: HashMap<_, _> = art.iter_mut().map(|a| (a.resource, a)).collect();
        for pose in poses {
            let mask = Arc::new(scaled(pose.mask));
            for variant in pose.variants {
                let name = Path::new(&variant.image)
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .context("Invalid expression ID")?;
                let Some(entry) = entries.get_mut(name) else {
                    continue;
                };
                let path = Path::new(entry.path);
                let Some(root) = path.ancestors().nth(2) else {
                    continue;
                };
                // A custom pack using the same script IDs keeps its own art.
                if !root.ends_with("tomoyo-after/art") || path != root.join(&variant.image) {
                    continue;
                }
                let body = read(root, &pose.base)?;
                let face = match variant.source {
                    Some(source) => read(root, &source)?,
                    None => crate::asset_data::resolve(entry.bytes.context("Missing expression")?),
                };
                entry.size = pose.size.map(|v| v as f32);
                entry.sprite_rect = pose.rect;
                let layer = Layer {
                    body,
                    face,
                    transform: variant.transform.map(|[a, b, u, v]| {
                        // Pixel centres move by half a pixel when doubling the canvas.
                        let s = SCALE as f32;
                        let half = (s - 1.) * 0.5;
                        [
                            a,
                            b,
                            u * s + half * (1. - a + b),
                            v * s + half * (1. - a - b),
                        ]
                    }),
                    detail: variant.detail.map(scaled),
                    overhang: variant.overhang.map(|r| r.map(|x| x * SCALE)),
                    mask: variant
                        .mask
                        .map(scaled)
                        .map(Arc::new)
                        .unwrap_or_else(|| mask.clone()),
                };
                ensure!(
                    layers.by_texture.insert(entry.texture, layer).is_none(),
                    "Duplicate expression {name}"
                );
            }
        }
        Ok(layers)
    }

    fn body(&self, bytes: &'static [u8]) -> Result<Arc<RgbaImage>> {
        let mut cache = self.bodies.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = cache.iter().position(|(key, _)| std::ptr::eq(*key, bytes)) {
            let item = cache.remove(i);
            let body = item.1.clone();
            cache.push(item);
            return Ok(body);
        }
        let body = Arc::new(image::load_from_memory(bytes)?.into_rgba8());
        if cache.len() == 3 {
            cache.remove(0);
        }
        cache.push((bytes, body.clone()));
        Ok(body)
    }

    pub(super) fn decode(&self, index: usize, bytes: &[u8]) -> Result<DynamicImage> {
        let Some(layer) = self.by_texture.get(&index) else {
            return Ok(image::load_from_memory(bytes)?);
        };
        let mut pixels = self.body(layer.body)?.as_ref().clone();
        let source = image::load_from_memory(layer.face)?.into_rgba8();
        for contour in layer.mask.iter() {
            blend(
                &mut pixels,
                &source,
                contour,
                layer.transform,
                layer.overhang,
            );
        }
        if let Some(detail) = &layer.detail {
            let original = image::load_from_memory(bytes)?.into_rgba8();
            for contour in detail {
                blend(&mut pixels, &original, contour, None, None);
            }
        }
        Ok(DynamicImage::ImageRgba8(pixels))
    }
}

fn blend(
    body: &mut RgbaImage,
    face: &RgbaImage,
    contour: &[[u32; 3]],
    transform: Option<[f32; 4]>,
    overhang: Option<[u32; 4]>,
) {
    let top = contour[0][0];
    let bottom = contour[contour.len() - 1][0];
    for pair in contour.windows(2) {
        let [y0, l0, r0] = pair[0];
        let [y1, l1, r1] = pair[1];
        for y in y0..y1.min(body.height()) {
            let t = (y - y0) as f32 / (y1 - y0) as f32;
            let left = l0 as f32 * (1. - t) + l1 as f32 * t;
            let right = r0 as f32 * (1. - t) + r1 as f32 * t;
            // A tilted fringe needs a longer fade above the brows.
            let above = (y - top) as f32 / if transform.is_some() { 3.5 } else { 1. };
            let dy = above.min((bottom - y) as f32);
            for x in left.ceil() as u32..(right as u32).min(body.width()) {
                let overhang =
                    overhang.is_some_and(|[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y));
                let dst = body.get_pixel_mut(x, y);
                if dst[3] == 0 && !overhang {
                    continue;
                }
                let src = if let Some([a, b, u, v]) = transform {
                    let (x, y) = (x as f32, y as f32);
                    let Some(px) = image::imageops::interpolate_bilinear(
                        face,
                        a * x - b * y + u,
                        b * x + a * y + v,
                    ) else {
                        continue;
                    };
                    px
                } else {
                    let Some(&px) = face.get_pixel_checked(x, y) else {
                        continue;
                    };
                    px
                };
                // Only a few comic mouths extend beyond the chin. Everywhere
                // else keep the pose's alpha, including translucent strands.
                let edge = dy.min(x as f32 - left).min(right - x as f32);
                let f = (edge / (10. * SCALE as f32)).clamp(0., 1.);
                let coverage = f * f * (3. - 2. * f) * src[3] as f32;
                if overhang && coverage > dst[3] as f32 {
                    *dst = src;
                    dst[3] = coverage.round() as u8;
                    continue;
                }
                let w = coverage / 255.;
                for c in 0..3 {
                    dst[c] = (dst[c] as f32 + w * (src[c] as f32 - dst[c] as f32)).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
