#!/usr/bin/env python3
"""Derive remake <-> SiglusEngine mapping tables from a local, read-only reference copy.

The script never writes into the original game directory.  Point ``--reference`` at a
copy (the repository uses ``.legacy-ref/``, which is git-ignored) and it produces the
small index-only JSON files under ``assets/legacy/``.  Those outputs contain names,
array indices and source line numbers; they never contain script text.

Usage::

    python tools/build_legacy_tables.py --reference .legacy-ref

Inputs (all optional, each output is skipped when its input is missing):
  <ref>/gei/Gameexe.ini              Gameexe restored by `siglus-ssu -x --gei`
  <ref>/pck/<out>/decompiled/*.ss    decompiled scripts
  <ref>/pck/<out>/*.dat.txt          bytecode disassembly
  assets/direction/opening.json      remake direction steps (source line numbers)
  assets/audio/provenance.json       authoritative original music -> theme mapping
  assets/audio/music-room.json       the 45 tracks the music room exposes
"""

from __future__ import annotations

import argparse
import collections
import json
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# Achievements are declared by the engine itself: the scripts call
# steam.set_achievement("ach_*").  Keep the remake ids 1..22 in catalogue order.
ACHIEVEMENT_IDS = {
    "ach_prologue": 1,
    "ach_scenario_clear": 2,
    "ach_nagisa": 3,
    "ach_fuko": 4,
    "ach_kotomi": 5,
    "ach_kyou": 6,
    "ach_tomoyo": 7,
    "ach_yukine": 8,
    "ach_misae": 9,
    "ach_mei": 10,
    "ach_kappei": 11,
    "ach_koumura": 12,
    "ach_ryou": 13,
    "ach_first_light": 14,
    "ach_all_lights": 15,
    "ach_true_end": 16,
    "ach_fuko_master": 17,
    "ach_tomoyo_final_weapon": 18,
    "ach_furukawa_bakers": 19,
    "ach_gamebook": 20,
    "ach_jet_saitou": 21,
    "ach_sunohara_badend": 22,
}

# The six address slots the original engine keeps in namae().  The remake models
# them as boolean flags; `src/ui/text.rs::resolve_names` is the only consumer.
NAME_SLOTS = {
    "％Ａ": "@名前＿渚＿渚",
    "％Ｃ": "@呼称＿朋也→渚＿渚",
    "％Ｅ": "@呼称＿渚→朋也＿朋也くん",
    "％Ｆ": "@呼称＿早苗→朋也＿朋也さん",
    "％Ｄ": "@呼称＿朋也→公子＿伊吹先生",
    "％Ｂ": "@名前＿秋生＿秋生",
}

ASSIGN_RE = re.compile(r"expr=global\.([a-z]+)\[(\d+)\]\s*=\s*(.+)")
NAMAE_RE = re.compile(r'global\.namae\("([^"]+)"\)\s*=\s*(.+)')
NL_RE = re.compile(r"CD_NL (\d+)")
ACHIEVEMENT_RE = re.compile(r'set_achievement\("([^"]+)"\)')
BGM_RE = re.compile(r'#BGM\.(\d{3})\s*=\s*"([^"]+)"')


def read_text(path: Path) -> str:
    raw = path.read_bytes()
    for encoding in ("utf-8", "utf-8-sig", "cp932"):
        try:
            return raw.decode(encoding)
        except UnicodeDecodeError:
            continue
    return raw.decode("utf-8", "replace")


def find_reference_root(reference: Path) -> Path:
    """Locate the decompiled/disassembly folder regardless of the ssu output name."""
    pck = reference / "pck"
    if not pck.is_dir():
        return pck
    for child in pck.iterdir():
        if child.is_dir() and any(child.glob("*.dat.txt")):
            return child
    return pck


def index_assignments(disassembly: str) -> dict[int, list[tuple[str, int, str]]]:
    """Map a source line number to the global array writes emitted for it."""
    start = disassembly.find("---- scn_bytes disassembly ----")
    if start < 0:
        return {}
    current = None
    out: dict[int, list[tuple[str, int, str]]] = collections.defaultdict(list)
    for line in disassembly[start:].splitlines():
        marker = NL_RE.search(line)
        if marker:
            current = int(marker.group(1))
            continue
        if current is None:
            continue
        assign = ASSIGN_RE.search(line)
        if assign:
            out[current].append((assign.group(1), int(assign.group(2)), assign.group(3).strip()))
    return out


# Two remake flags are not written at the line the remake records. The original
# scripts `farcall("seen9999", ...)` and that scene assigns the global directly,
# so line alignment cannot see them. Verified against the seen9999 bytecode:
#   CD_NL 265  -> global.g[41] = 1   (reached after the staff-roll farcall)
#   CD_NL 1002 -> global.g[42] = 1   (immediately before ach_furukawa_bakers)
LINE_INDEPENDENT = {
    "@スタッフロール見た": ("g", 41),
    "@野球エンド見た": ("g", 42),
}


def build_variables(reference: Path) -> dict:
    direction = json.loads((REPO / "assets/direction/opening.json").read_text(encoding="utf-8"))
    steps = direction["steps"]
    assigns = [s for s in steps if s.get("kind") == "assign" and "source" in s]
    root = find_reference_root(reference)
    cache: dict[str, dict] = {}
    votes: dict[str, collections.Counter] = collections.defaultdict(collections.Counter)
    unmatched = collections.Counter()

    for step in assigns:
        variable = step["variable"]
        source = step["source"]
        name = source["file"]
        if name not in cache:
            dat = root / name.replace(".ss", ".dat.txt")
            cache[name] = index_assignments(read_text(dat)) if dat.is_file() else {}
        hits = cache[name].get(source["line"], [])
        if not hits:
            unmatched[name] += 1
            continue
        for array, index, _value in hits:
            votes[variable][(array, int(index))] += 1

    every: set[str] = set()
    for step in steps:
        if step.get("kind") == "assign":
            every.add(step["variable"])

    rows = []
    for variable in sorted(every):
        forced = LINE_INDEPENDENT.get(variable)
        if forced is not None:
            array, index = forced
            rows.append(
                {
                    "variable": variable,
                    "array": array,
                    "index": int(index),
                    "hits": 1,
                    "total": 1,
                    "confidence": "verified",
                }
            )
            continue
        counter = votes.get(variable)
        if not counter:
            rows.append(
                {
                    "variable": variable,
                    "array": None,
                    "index": None,
                    "hits": 0,
                    "total": 0,
                    "confidence": "unmapped",
                }
            )
            continue
        (array, index), hits = counter.most_common(1)[0]
        total = sum(counter.values())
        confidence = "verified" if len(counter) == 1 and hits == total else "ambiguous"
        rows.append(
            {
                "variable": variable,
                "array": array,
                "index": int(index),
                "hits": int(hits),
                "total": int(total),
                "confidence": confidence,
            }
        )

    return {
        "version": 2,
        "source": "Siglus scene bytecode CD_NL line numbers matched to direction source.line",
        "persistent_flags": sorted(direction["persistent_flags"]),
        "rows": rows,
        "unmatched_assignment_sites": dict(sorted(unmatched.items())),
    }


def build_achievements(reference: Path) -> dict:
    root = find_reference_root(reference)
    sites: dict[str, list[dict]] = collections.defaultdict(list)
    for dat in sorted(root.glob("*.dat.txt")):
        text = read_text(dat)
        start = text.find("---- scn_bytes disassembly ----")
        if start < 0:
            continue
        current = None
        lines = text[start:].splitlines()
        for i, line in enumerate(lines):
            marker = NL_RE.search(line)
            if marker:
                current = int(marker.group(1))
                continue
            found = ACHIEVEMENT_RE.search(line)
            if not found:
                continue
            scene = dat.name[: -len(".dat.txt")]
            sites[found.group(1).lower()].append({"scene": scene, "line": current})

    rows = []
    for name, index in sorted(ACHIEVEMENT_IDS.items(), key=lambda kv: kv[1]):
        rows.append({"id": index, "steam_name": name.upper(), "sites": sites.get(name, [])})
    return {"version": 1, "source": "steam.set_achievement calls in SCN bytecode", "rows": rows}


def build_music(reference: Path) -> dict:
    ini = reference / "gei/Gameexe.ini"
    table = {}
    if ini.is_file():
        for match in BGM_RE.finditer(read_text(ini)):
            table[int(match.group(1))] = match.group(2)

    provenance = json.loads((REPO / "assets/audio/provenance.json").read_text(encoding="utf-8"))
    resource_to_theme = {}
    for entry in provenance:
        if entry.get("role") != "original music":
            continue
        source = entry.get("source_audio", "")
        output = entry.get("output", "")
        if not (source.startswith("bgm/") and source.endswith(".nwa")):
            continue
        if not (output.startswith("assets/audio/") and output.endswith(".ogg")):
            continue
        resource_to_theme[source[len("bgm/") : -len(".nwa")].upper()] = output[
            len("assets/audio/") : -len(".ogg")
        ]

    tracks = json.loads((REPO / "assets/audio/music-room.json").read_text(encoding="utf-8"))
    themes = {track["theme"] for track in tracks}

    rows = []
    for index in sorted(table):
        resource = table[index]
        theme = resource_to_theme.get(resource.upper())
        rows.append(
            {
                "index": index,
                "resource": resource,
                "theme": theme if theme in themes else None,
            }
        )
    return {
        "version": 1,
        "source": "Gameexe #BGM table joined to assets/audio/provenance.json",
        "rows": rows,
    }


def build_name_slots(reference: Path) -> dict:
    root = find_reference_root(reference)
    default_strings: dict[str, set[str]] = collections.defaultdict(set)
    sites: dict[str, list[dict]] = collections.defaultdict(list)
    for dat in sorted(root.glob("*.dat.txt")):
        text = read_text(dat)
        start = text.find("---- scn_bytes disassembly ----")
        if start < 0:
            continue
        current = None
        scene = dat.name[: -len(".dat.txt")]
        for line in text[start:].splitlines():
            marker = NL_RE.search(line)
            if marker:
                current = int(marker.group(1))
                continue
            found = NAMAE_RE.search(line)
            if not found:
                continue
            slot, expression = found.group(1), found.group(2).strip()
            if not slot.startswith("％"):
                continue
            if expression.startswith('"'):
                literal = expression.strip().strip('"')
                if literal.startswith("《") or literal.startswith("【"):
                    continue
                default_strings[slot].add(literal)
            sites[slot].append({"scene": scene, "line": current})

    rows = []
    for slot, flag in NAME_SLOTS.items():
        values = sorted(default_strings.get(slot, set()))
        rows.append(
            {
                "slot": slot,
                "flag": flag,
                "default_values": values,
                "sites": sites.get(slot, []),
            }
        )
    return {
        "version": 1,
        "source": "global.namae(%slot) assignments in SCN bytecode",
        "rows": rows,
    }


def build_node_index() -> dict:
    """Compact `(scene, line) -> node_id` index used by the importer crate.

    Kept separate from `assets/story/opening.json` so the importer only embeds a
    few megabytes instead of the full hundred.
    """
    story = json.loads((REPO / "assets/story/opening.json").read_text(encoding="utf-8"))
    scenes: dict[str, dict[str, str]] = collections.defaultdict(dict)
    ambiguous = 0
    for node in story["nodes"]:
        source = node.get("source")
        if not source:
            continue
        scene = source["scene"].lower()
        line = str(source["line"])
        previous = scenes[scene].get(line)
        if previous is not None and previous != node["id"]:
            ambiguous += 1
            continue
        scenes[scene][line] = node["id"]
    return {
        "version": 2,
        "source": "assets/story/opening.json source { scene, line } -> node id",
        "story_id": story["id"],
        "ambiguous_lines": ambiguous,
        "scenes": {name: dict(sorted(lines.items(), key=lambda kv: int(kv[0])))
                   for name, lines in sorted(scenes.items())},
    }


def write(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, ensure_ascii=False, indent=1, sort_keys=False) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {path.relative_to(REPO)}  ({path.stat().st_size} bytes)")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", default=".legacy-ref", help="local read-only reference copy")
    parser.add_argument(
        "--out", default="assets/legacy", help="where the index-only JSON tables are written"
    )
    args = parser.parse_args()

    reference = (REPO / args.reference).resolve()
    if not reference.is_dir():
        print(f"reference copy not found: {reference}", file=sys.stderr)
        return 2
    out = (REPO / args.out).resolve()

    write(out / "variables.json", build_variables(reference))
    write(out / "achievements.json", build_achievements(reference))
    write(out / "music.json", build_music(reference))
    write(out / "name-slots.json", build_name_slots(reference))
    write(out / "node-index.json", build_node_index())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
