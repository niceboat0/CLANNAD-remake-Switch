//! End-to-end pipeline: real reference copy to a temporary remake profile.
//!
//! `CLANNAD_LEGACY_REF` is the repository's `.legacy-ref/` directory in
//! development. Without it these tests report ok and do nothing, so CI stays
//! independent of original-game data.

use clannad_legacy::apply::{self, Mode};
use clannad_legacy::manifest::Manifest;
use clannad_legacy::plan::{self, Conflict, ImportPlan, Selection};
use clannad_legacy::Snapshot;
use std::path::{Path, PathBuf};

fn reference() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var("CLANNAD_LEGACY_REF").ok()?);
    root.join("original/SiglusEngine_Steam.exe")
        .is_file()
        .then(|| root.join("original"))
}

fn tempdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "clannad-e2e-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The Steam statistics path, when the developer points at it explicitly.
fn steam_stats() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var("CLANNAD_LEGACY_STEAM_STATS").ok()?);
    path.is_file().then_some(path)
}

#[test]
fn legacy38_real_install_yields_a_complete_plan() {
    let Some(root) = reference() else { return };
    let snapshot = Snapshot::read(&root, steam_stats()).expect("decode reference");
    let plan = plan::build(
        &snapshot,
        &Selection::All,
        Conflict::Skip,
        &std::collections::BTreeSet::new(),
    )
    .expect("plan");

    // 41 slots exist, 32 exact and 9 one line short.
    assert_eq!(plan.slots.len(), 41);
    let exact = plan.slots.iter().filter(|slot| !slot.line_adjusted).count();
    assert_eq!(exact, 32, "exact bookmark count drifted");
    assert!(
        plan.slots.iter().all(|slot| slot.importable() || slot.blocked.is_some()),
        "every slot must either import or explain why not"
    );

    // Target slots are the original number plus one, so they stay aligned.
    for slot in plan.importable_slots() {
        assert_eq!(slot.target_slot, slot.source_index as usize + 1);
    }

    // Account-wide progress comes through.
    assert!(plan.progress.flags.len() >= 20);
    assert!(plan.progress.cg.len() >= 100);
    assert!(plan.progress.music.len() >= 30);
    assert!(plan.progress.read_nodes.len() >= 1000);

    // Without Steam statistics no achievement may claim a timestamp.
    if steam_stats().is_none() {
        assert!(plan.achievements_without_time);
        assert!(plan.progress.achievements.values().all(Option::is_none));
    } else {
        assert!(!plan.achievements_without_time);
        assert!(plan.progress.achievements.values().any(Option::is_some));
    }
}

#[test]
fn legacy39_real_install_applies_idempotently_and_writes_a_manifest() {
    let Some(root) = reference() else { return };
    let snapshot = Snapshot::read(&root, steam_stats()).expect("decode reference");
    let dir = tempdir("apply");
    let plan = plan::build(
        &snapshot,
        &Selection::All,
        Conflict::Skip,
        &apply::occupied_slots(&dir),
    )
    .expect("plan");

    let applied = apply::apply_progress(&plan, &dir).expect("first apply");
    let first: std::collections::BTreeMap<String, Vec<u8>> = files(&dir);
    apply::apply_progress(&plan, &dir).expect("second apply");
    let second = files(&dir);
    assert_eq!(first, second, "re-import must be byte identical");

    apply::write_manifest(&plan, &applied, &dir, "savedata_zh", None, "epoch:0").expect("manifest");
    let manifest = Manifest::load(&dir).expect("manifest readable");
    assert!(manifest.slots.is_empty());
    assert!(manifest.progress.flags >= 20);
    assert!(manifest.progress.achievements >= 1);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy40_selection_and_conflict_hold_on_the_real_install() {
    let Some(root) = reference() else { return };
    let snapshot = Snapshot::read(&root, steam_stats()).expect("decode reference");
    let dir = tempdir("select");
    // Pretend the remake already saved over the destination of original slot 0.
    std::fs::write(dir.join("slot-1.json"), b"{}").unwrap();
    let occupied = apply::occupied_slots(&dir);
    assert!(occupied.contains(&1));

    let one = plan::build(&snapshot, &Selection::One(0), Conflict::Skip, &occupied).unwrap();
    assert_eq!(one.slots.len(), 1);
    assert!(!one.slots[0].importable(), "skip must refuse the taken slot");

    let append = plan::build(&snapshot, &Selection::One(0), Conflict::Append, &occupied).unwrap();
    assert_eq!(append.slots[0].target_slot, 2);

    let range = plan::build(&snapshot, &Selection::Range(0, 4), Conflict::Append, &occupied).unwrap();
    assert_eq!(range.slots.len(), 5);
    let targets: Vec<usize> = range.importable_slots().map(|slot| slot.target_slot).collect();
    assert_eq!(
        targets,
        vec![2, 3, 4, 5, 6],
        "append must fill forward without collisions"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy41_mode_default_is_dry_run() {
    // Guards the safety default: nothing writes unless --apply is passed.
    assert_eq!(Mode::default(), Mode::DryRun);
}

#[test]
fn legacy42_plan_report_text_mentions_every_slot() {
    let Some(root) = reference() else { return };
    let snapshot = Snapshot::read(&root, steam_stats()).expect("decode reference");
    let plan: ImportPlan = plan::build(
        &snapshot,
        &Selection::All,
        Conflict::Skip,
        &std::collections::BTreeSet::new(),
    )
    .unwrap();
    let text = apply::describe(&plan);
    assert!(text.contains("存档位"));
    for slot in plan.importable_slots() {
        assert!(
            text.contains(&format!("{:04}", slot.source_index)),
            "report must list slot {:04}",
            slot.source_index
        );
    }
    let _ = Path::new("unused");
}

fn files(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                out.insert(name.to_string(), std::fs::read(&path).unwrap_or_default());
            }
        }
    }
    out
}
