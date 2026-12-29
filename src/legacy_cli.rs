//! `--import-legacy` command line.
//!
//! Two-step by design: `--dry-run` prints what would happen and writes nothing;
//! `--apply` writes into empty manual slots and merges account progress.
//! The original installation is only ever read.

use clannad_legacy::Snapshot;
use clannad_legacy::apply::{self, Mode};
use clannad_legacy::plan::{self, Conflict, ImportPlan, Selection};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Story directory the remake writes saves into.
pub const STORY_ID: &str = "clannad-april14-and-april15-two-scenes-v5";

const USAGE: &str = "\
用法: clannad-remake --import-legacy <原版安装目录或存档文件夹> [选项]

选项:
  --steam-stats <文件>    Steam 成就统计 (UserGameStats_<id>_324160.bin)，用于原始时间戳
  --saves <目录>          重制版存档目录（默认自动定位）
  --select <规格>         导入范围: 空=全部, \"7\"=单个, \"3-17\"=区间
  --conflict <策略>       append（默认，依次填入空位）| skip（跳过序列中已占用的位置）
  --dry-run               只报告，不写入（默认）
  --apply                 实际写入
  --report <文件>         同时把报告写成 JSON
";

/// Run the sub-command if the arguments ask for it.
///
/// Returns `Some(exit code)` when the process should exit, `None` to continue
/// with the normal game start.
pub fn run(args: impl Iterator<Item = OsString>) -> anyhow::Result<Option<i32>> {
    let args: Vec<OsString> = args.collect();
    let Some(position) = args.iter().position(|a| a == "--import-legacy") else {
        return Ok(None);
    };
    let mut options = Options::default();
    let mut index = position + 1;
    while index < args.len() {
        let arg = args[index].to_string_lossy().into_owned();
        let value = args
            .get(index + 1)
            .map(|v| v.to_string_lossy().into_owned());
        match arg.as_str() {
            "--original-dir" | "--root" => {
                options.root = value.map(PathBuf::from);
                index += 2;
            }
            "--steam-stats" => {
                options.steam_stats = value.map(PathBuf::from);
                index += 2;
            }
            "--saves" => {
                options.saves = value.map(PathBuf::from);
                index += 2;
            }
            "--select" => {
                options.select = value.unwrap_or_default();
                index += 2;
            }
            "--conflict" => {
                options.conflict = match value.as_deref().unwrap_or("skip") {
                    "append" => Conflict::Append,
                    "skip" => Conflict::Skip,
                    other => anyhow::bail!("未知的冲突策略：{other}"),
                };
                index += 2;
            }
            "--report" => {
                options.report = value.map(PathBuf::from);
                index += 2;
            }
            "--dry-run" => {
                options.mode = Mode::DryRun;
                index += 1;
            }
            "--apply" => {
                options.mode = Mode::Apply;
                index += 1;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(Some(0));
            }
            other if other.starts_with("--") => {
                anyhow::bail!("未知选项：{other}\n\n{USAGE}");
            }
            other => {
                options.root = Some(PathBuf::from(other));
                index += 1;
            }
        }
    }

    let Some(root) = options.root.clone() else {
        anyhow::bail!("需要原版安装目录\n\n{USAGE}");
    };
    let code = execute(&root, &options)?;
    Ok(Some(code))
}

struct Options {
    root: Option<PathBuf>,
    steam_stats: Option<PathBuf>,
    saves: Option<PathBuf>,
    select: String,
    conflict: Conflict,
    mode: Mode,
    report: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            root: None,
            steam_stats: None,
            saves: None,
            select: String::new(),
            conflict: Conflict::default(),
            mode: Mode::DryRun,
            report: None,
        }
    }
}

fn execute(root: &Path, options: &Options) -> anyhow::Result<i32> {
    // The decoder only reads; `Source::open` validates the engine and saves.
    let snapshot = Snapshot::read(root, options.steam_stats.clone())?;
    let save_dir = match &options.saves {
        Some(path) => path.clone(),
        None => default_save_dir(&snapshot)?,
    };
    protect_source(&snapshot.source, &save_dir)?;
    if let Some(path) = &options.report {
        protect_source(&snapshot.source, path)?;
    }
    let occupied: BTreeSet<usize> = apply::occupied_slots(&save_dir);
    let selection = Selection::parse(&options.select)?;
    let plan = plan::build(&snapshot, &selection, options.conflict, &occupied)?;
    apply::ensure_unique_targets(&plan)?;

    let report = Report::from(&plan, &snapshot, &save_dir, options.mode);
    println!("{}", report.text);
    if let Some(note) = apply::achievement_note(&plan) {
        println!("注意：{note}");
    }
    if let Some(path) = &options.report {
        use std::io::Write;
        let bytes = serde_json::to_vec_pretty(&report.json)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(&bytes)?;
        println!("报告已写入 {}", path.display());
    }
    if options.mode == Mode::DryRun {
        println!("（未写入存档；加 --apply 执行）");
        return Ok(0);
    }

    let mut playback = if plan.importable_slots().next().is_some() {
        Some((
            crate::story::Engine::embedded()?,
            crate::direction::Director::embedded()?,
        ))
    } else {
        None
    };
    let mut applied = apply::apply_progress(&plan, &save_dir)?;
    if let Some((engine, director)) = &mut playback {
        for slot in plan.importable_slots() {
            let result = (|| {
                let bookmark = crate::legacy::slots::slot_snapshot(engine, director, slot)?;
                crate::legacy::slots::write_slot(&save_dir, slot.target_slot, &bookmark)
            })();
            match result {
                Ok(true) => applied.slots.push(slot.target_slot),
                Ok(false) => applied
                    .skipped
                    .push((slot.source_index, "目标档位已被占用".to_owned())),
                Err(error) => applied.skipped.push((slot.source_index, error.to_string())),
            }
        }
    }
    let stamp = now_stamp();
    let save_root = snapshot
        .source
        .save_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("savedata_zh");
    apply::write_manifest(
        &plan,
        &applied,
        &save_dir,
        save_root,
        options.steam_stats.as_deref().and_then(Path::to_str),
        &stamp,
    )?;
    println!(
        "已写入：存档位 {}、旗标 {}、成就 {}、CG {}、音乐 {}、已读 {}",
        applied.slots.len(),
        applied.flags,
        applied.achievements,
        applied.cg,
        applied.music,
        applied.read_nodes
    );
    for (index, reason) in &applied.skipped {
        eprintln!("原版档位 {index:04} 导入失败：{reason}");
    }
    Ok(i32::from(!applied.skipped.is_empty()))
}

/// Reject destinations inside the original installation, including symlinked roots.
#[cfg(target_os = "horizon")]
pub fn protect_source(source: &clannad_legacy::Source, path: &Path) -> anyhow::Result<()> {
    let normalize = |path: &Path| -> anyhow::Result<PathBuf> {
        let path = path.to_string_lossy().to_lowercase();
        anyhow::ensure!(path.starts_with("sdmc:/") || path.starts_with("save:/"), "请输入 SD 卡上的完整路径");
        let path = PathBuf::from(path);
        anyhow::ensure!(!path.components().any(|c| matches!(c, std::path::Component::ParentDir)), "路径含有上级目录");
        Ok(path)
    };
    let destination = normalize(path)?;
    anyhow::ensure!(
        !destination.starts_with(normalize(&source.root)?)
            && !destination.starts_with(normalize(&source.save_dir)?),
        "请选择重制版存档位置"
    );
    Ok(())
}

#[cfg(not(target_os = "horizon"))]
pub fn protect_source(source: &clannad_legacy::Source, path: &Path) -> anyhow::Result<()> {
    let root = source.root.canonicalize()?;
    let saves = source.save_dir.canonicalize()?;
    let absolute = std::path::absolute(path)?;
    let mut ancestor = absolute.as_path();
    loop {
        match ancestor.canonicalize() {
            Ok(resolved) => {
                anyhow::ensure!(
                    !resolved.starts_with(&root) && !resolved.starts_with(&saves),
                    "请将导入结果写入重制版存档目录：{}",
                    path.display()
                );
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                ancestor = ancestor.parent().ok_or(error)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// Same location the game itself uses for saves.
fn default_save_dir(_snapshot: &Snapshot) -> anyhow::Result<PathBuf> {
    Ok(crate::persistence::save_directory()?.join(crate::legacy_cli::STORY_ID))
}

/// RFC 3339-ish timestamp used by the import manifest.
///
/// Seconds since the epoch keep the value machine-sortable without pulling a
/// timezone database into the import path.
pub fn now_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch:{seconds}")
}

/// Printed and optionally serialised summary.
struct Report {
    text: String,
    json: serde_json::Value,
}

impl Report {
    fn from(plan: &ImportPlan, snapshot: &Snapshot, save_dir: &Path, mode: Mode) -> Self {
        let mut text = String::new();
        text.push_str(&format!("原版目录：{}\n", snapshot.source.root.display()));
        text.push_str(&format!("重制版存档：{}\n", save_dir.display()));
        text.push_str(&format!(
            "模式：{}\n",
            if mode == Mode::Apply {
                "写入"
            } else {
                "演练"
            }
        ));
        text.push_str(&apply::describe(plan));
        text.push_str(&format!(
            "无法对应的变量（不影响分支）：{}\n",
            plan.unresolved_variables.join("、")
        ));
        let json = serde_json::json!({
            "source": snapshot.source.root.display().to_string(),
            "saves": save_dir.display().to_string(),
            "slots": plan.slots.iter().map(|slot| serde_json::json!({
                "source_index": slot.source_index,
                "target_slot": slot.target_slot,
                "node_id": slot.node_id,
                "line_adjusted": slot.line_adjusted,
                "day": slot.day,
                "blocked": slot.blocked,
            })).collect::<Vec<_>>(),
            "rejected": plan.rejected,
            "progress": {
                "flags": plan.progress.flags.len(),
                "achievements": plan.progress.achievements.len(),
                "cg": plan.progress.cg.len(),
                "music": plan.progress.music.len(),
                "read_nodes": plan.progress.read_nodes.len(),
            },
            "achievements_without_time": plan.achievements_without_time,
            "unresolved_variables": plan.unresolved_variables,
        });
        Self { text, json }
    }
}
