//! Bind the remake's script and staging to the selected player's edition.
use super::scenario_lz;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, hash_map::Entry},
    fs,
    path::Path,
};

pub fn language(bytes: &[u8]) -> Result<bool> {
    match format!("{:x}", Sha256::digest(bytes)).as_str() {
        "fcf62245a39e345f5c0cc081670fdc9415ca700fcb5d80f782558d6ea3cf4db6" => Ok(true),
        "8956e73244efa34b667dd09427c30f44378026f8c5cb2d96948b418d4dce0e8b" => Ok(false),
        _ => bail!("不支持此版 SEEN.TXT，请选择《智代 After》RealLive 版目录"),
    }
}

fn word(data: &[u8], pos: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(
        data.get(pos..)
            .and_then(|s| s.get(..4))
            .context("SEEN.TXT 目录不完整")?
            .try_into()?,
    ) as usize)
}
fn chapter(bytes: &[u8], id: usize) -> Result<Vec<u8>> {
    ensure!(id < 10000, "无效的章节编号");
    let off = word(bytes, id * 8)?;
    let size = word(bytes, id * 8 + 4)?;
    let scene = bytes
        .get(off..)
        .and_then(|s| s.get(..size))
        .context("原版章节不完整")?;
    let start = word(scene, 0x20)?;
    let len = word(scene, 0x24)?;
    let packed = word(scene, 0x28)?;
    ensure!(
        word(scene, 4)? == 10002 && len <= 16 << 20,
        "不支持的原版章节格式"
    );
    let data = scene
        .get(start..)
        .and_then(|s| s.get(..packed))
        .context("原版章节数据缺失")?;
    let block = scenario_lz::decompress(data, len)?;
    ensure!(block.len() == len, "原版章节长度不符");
    Ok(block)
}

type Strings = HashMap<String, (String, Option<[usize; 3]>, String)>;
pub fn prepare(
    bytes: &[u8],
    japanese: bool,
    remake: &Path,
    tmp: &Path,
    layout: &mut Value,
) -> Result<()> {
    let strings: Strings = serde_json::from_slice(&fs::read(remake.join("localization.json"))?)?;
    let mut chapters = HashMap::new();
    let mut bind = |item: &mut Value, zh: &str, ja: &str| -> Result<()> {
        let key = item[zh]
            .as_str()
            .and_then(|s| s.strip_prefix("@ta:"))
            .context("外传文本索引无效")?;
        let (translation, location, rewrite) = strings
            .get(key)
            .with_context(|| format!("外传文本缺失 {key}"))?;
        if item.get(ja).is_some() {
            let line = if !japanese {
                translation.clone()
            } else if let Some([id, start, len]) = *location {
                let block = match chapters.entry(id) {
                    Entry::Vacant(e) => e.insert(
                        chapter(bytes, id).with_context(|| format!("无法导入 SEEN{id:04}"))?,
                    ),
                    Entry::Occupied(e) => e.into_mut(),
                };
                let raw = block
                    .get(start..)
                    .and_then(|s| s.get(..len))
                    .context("原版文本位置无效")?;
                encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling_and_without_replacement(raw)
                    .context("无法读取日文文本")?
                    .into_owned()
            } else if !rewrite.is_empty() {
                rewrite.clone()
            } else {
                translation.clone()
            };
            item[ja] = Value::String(line);
        }
        item[zh] = Value::String(translation.clone());
        Ok(())
    };
    let out = tmp.join("edition");
    let mut story: Value = serde_json::from_slice(&fs::read(remake.join("nodes.json"))?)?;
    for node in story["nodes"].as_array_mut().context("缺少外传节点")? {
        bind(node, "text", "japanese_text")?;
        for choice in node["choices"].as_array_mut().context("缺少外传分支")? {
            bind(choice, "text", "japanese_text")?;
        }
    }
    fs::write(out.join("story.json"), serde_json::to_vec(&story)?)?;
    drop(story);
    let mut score: Value = serde_json::from_slice(&fs::read(remake.join("stage.json"))?)?;
    for step in score["steps"].as_array_mut().context("缺少外传演出")? {
        if let Some(opts) = step.get_mut("options").and_then(Value::as_array_mut) {
            for option in opts {
                bind(option, "text", "japanese_text")?;
            }
        }
    }
    fs::write(out.join("direction.json"), serde_json::to_vec(&score)?)?;
    for caption in layout["captions"]
        .as_object_mut()
        .context("缺少画面文字")?
        .values_mut()
    {
        bind(caption, "chinese", "japanese")?;
    }
    fs::copy(remake.join("loops.json"), out.join("music-loops.json"))?;
    Ok(())
}
