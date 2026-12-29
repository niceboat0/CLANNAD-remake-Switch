#!/usr/bin/env python3
"""Package an independent expansion remake bundle (e.g. Tomoyo After, Hikari) with SHA256SUMS."""
import argparse
import hashlib
import json
import sys
from verify_audio_policy import tomoyo_remake_files
from pathlib import Path
import tempfile
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / ".github/ci"))
import expansion_torrent


def build(work: str, revision: int, source: Path | None, output: Path | None, base: Path | None = None):
    if work not in ("tomoyo-after", "hikari"):
        raise ValueError(f"不支持的追加篇章：{work}")
    if not 1 <= revision <= 0xFFFFFFFF:
        raise ValueError("修订号必须是正的 32 位整数")
    src = source or (ROOT / "assets" / work)
    if not src.is_dir():
        raise ValueError(f"找不到追加篇章资源目录：{src}")

    if base is not None and work != "tomoyo-after":
        raise ValueError("目前仅支持智代 After 差分包")
    tag = f"{'content' if base else 'expansion'}-{work}-r{revision}"
    out_dir = output or (ROOT / "dist" / tag)
    if out_dir.exists():
        raise ValueError(f"输出目录已存在：{out_dir}")
    out_dir.parent.mkdir(parents=True, exist_ok=True)

    files = sorted(p for p in src.rglob("*") if p.is_file())
    if src.is_symlink() or any(p.is_symlink() for p in src.rglob("*")):
        raise ValueError("追加篇章资源不能包含符号链接")
    inventory, previous = {}, {}
    if work == "tomoyo-after":
        expected = tomoyo_remake_files(ROOT, folder=src)
        if {f"assets/{work}/{p.relative_to(src).as_posix()}" for p in files} != expected:
            raise ValueError("智代 After 仅允许发布自制数据与已校验的 Q98 美术")
        for file in files:
            with file.open("rb") as stream:
                inventory[file.relative_to(src).as_posix()] = hashlib.file_digest(stream, "sha256").hexdigest()
            if file.suffix == ".json":
                json.loads(file.read_bytes())
        ui = json.loads((src / "presentation.json").read_bytes())
        if ui.get("schema") != 1 or set(ui) != {"schema", "title", "timeline", "gallery", "music", "bridge", "credits"}:
            raise ValueError("篇章界面配置缺失或版本错误")
        if base:
            with ZipFile(base) as zf:
                record = json.loads(zf.read("expansion.json"))
            if (record["schema"] != 2 or record["work"] != work
                    or record["revision"] < 1 or record["revision"] != revision - 1):
                raise ValueError("基准包必须为同一作品的上一修订版")
            previous = record["files"]
            if previous == inventory:
                raise ValueError("与上一版相同，无需生成差分包")
    if not files:
        raise ValueError(f"追加篇章目录为空：{src}")

    with tempfile.TemporaryDirectory(dir=out_dir.parent) as tmp:
        stage = Path(tmp)
        changed = {key for key in inventory.keys() | previous.keys() if inventory.get(key) != previous.get(key)}
        suffix = "-ui" if base and changed <= {"presentation.json", "ui/title.webp", "scenes.json"} else ""
        archive = stage / f"clannad-remake-{tag}{suffix}.zip"
        with ZipFile(archive, "w", compression=ZIP_STORED) as zf:
            if inventory:
                manifest = dict(schema=2, work=work, revision=revision,
                                base_revision=revision - 1 if base else 0, files=inventory)
                zf.writestr(ZipInfo("expansion.json"), json.dumps(manifest, sort_keys=True), ZIP_DEFLATED)
            count = 0
            for file in files:
                name = file.relative_to(src).as_posix()
                if name in previous and previous[name] == inventory[name]:
                    continue
                data = file.read_bytes()
                if inventory and hashlib.sha256(data).hexdigest() != inventory[name]:
                    raise ValueError(f"打包期间资源发生变化：{name}")
                zf.writestr(ZipInfo(f"assets/{work}/{name}"), data,
                            ZIP_DEFLATED if file.suffix == ".json" else ZIP_STORED)
                count += 1
        with archive.open("rb") as stream:
            zip_hash = hashlib.file_digest(stream, "sha256").hexdigest()
        seed = expansion_torrent.create(archive, zip_hash)
        seed_hash = hashlib.sha256(seed.read_bytes()).hexdigest()
        (stage / "SHA256SUMS.txt").write_text(
            f"{zip_hash}  {archive.name}\n{seed_hash}  {seed.name}\n", encoding="utf-8")
        stage.rename(out_dir)
    print(f"Built {tag}: {count} files -> {out_dir / archive.name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", required=True, choices=["tomoyo-after", "hikari"])
    parser.add_argument("--revision", type=int, required=True)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--base", type=Path, help="上一版完整包或差分 ZIP，指定后仅输出变更文件")
    args = parser.parse_args()
    build(args.work, args.revision, args.source, args.output, args.base)


if __name__ == "__main__":
    main()
