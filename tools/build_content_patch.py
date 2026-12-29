#!/usr/bin/env python3
"""Build a v2 content hot-update ZIP (`content.json` + assets + `SHA256SUMS.txt`).

Supports standard art, Q98, thumbnails, UI/gallery/music/achievement/credits data,
captions/text/audio/movie bindings, direction/story/timeline updates, and retractions.
"""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from zipfile import ZIP_STORED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]


def default_engine_version() -> str:
    """Keep min_engine_version in step with the checked-out game version."""
    for line in (ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line.startswith("version ="):
            return line.split('"', 2)[1]
    raise ValueError("无法从 Cargo.toml 读取游戏版本")


KIND_RULES = [
    ("assets/art-q98/", "art_q98"),
    ("assets/art/", "standard_art"),
    ("assets/cg-gallery/thumbnails", "art_thumbnail"),
    ("assets/cg-gallery/catalog.json", "cg_gallery_catalog"),
    ("assets/cg-gallery/people.json", "cg_gallery_people"),
    ("assets/audio/music-room.json", "music_room_catalog"),
    ("assets/ui/achievements/catalog.json", "achievement_catalog"),
    ("assets/ui/", "ui_asset"),
    ("assets/branding/staff/", "credits_data"),
    ("assets/cinematics/true-credits/layout.json", "credits_data"),
    ("assets/story/native-captions.json", "captions"),
    ("assets/story/album-covers.json", "album_covers"),
    ("assets/story/checkpoints.json", "checkpoints"),
    ("assets/story/timeline.json", "timeline_catalog"),
    ("assets/story/timeline-scenes.json", "timeline_scenes"),
    ("assets/story/opening.json", "story_script"),
    ("assets/direction/opening.json", "direction_script"),
    ("assets/audio/", "audio_binding"),
]

EXEC_MAGICS = (b"\x7fELF", b"MZ", b"\xfe\xed\xfa\xce", b"\xfe\xed\xfa\xcf", b"\xce\xfa\xed\xfe", b"\xcf\xfa\xed\xfe", b"#!")


def infer_kind(rel_path: str) -> str:
    for prefix, kind in KIND_RULES:
        if rel_path.startswith(prefix):
            return kind
    raise ValueError(f"无法自动识别内容类型：{rel_path}")


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def build(
    work: str,
    revision: int,
    min_engine: str,
    group_id: str,
    description: str,
    assets: list[str],
    retracts: list[str],
    output: Path | None,
    capabilities: list[str],
):
    if work not in ("main", "tomoyo-after", "hikari"):
        raise ValueError(f"不支持的作品标识：{work}")
    if revision < 1:
        raise ValueError("修订号必须 >= 1")
    if not assets and not retracts:
        raise ValueError("请至少提供一个 --asset 或 --retract 路径")

    tag = f"content-{work}-r{revision}"
    out_dir = output or (ROOT / "dist" / tag)
    if out_dir.exists():
        raise ValueError(f"输出目录已存在：{out_dir}")
    out_dir.parent.mkdir(parents=True, exist_ok=True)

    operations = []
    files_to_pack = []
    for raw in assets:
        rel = Path(raw).as_posix()
        if rel.startswith("/") or ".." in Path(rel).parts:
            raise ValueError(f"禁止越界路径：{rel}")
        full = ROOT / rel
        if not full.is_file() or full.is_symlink():
            raise ValueError(f"资产文件不存在或为符号链接：{rel}")
        data = full.read_bytes()
        if any(data.startswith(m) for m in EXEC_MAGICS):
            raise ValueError(f"内容更新包禁止包含可执行文件：{rel}")
        operations.append(
            dict(
                op="replace",
                kind=infer_kind(rel),
                path=rel,
                sha256=digest(data),
            )
        )
        files_to_pack.append((rel, data))

    for raw in retracts:
        rel = Path(raw).as_posix()
        if rel.startswith("/") or ".." in Path(rel).parts:
            raise ValueError(f"禁止越界路径：{rel}")
        operations.append(dict(op="retract", kind=infer_kind(rel), path=rel))

    manifest = dict(
        schema=1,
        work=work,
        revision=revision,
        min_engine_version=min_engine,
        max_engine_version=None,
        required_capabilities=capabilities,
        groups=[dict(id=group_id, description=description, operations=operations)],
    )
    meta_bytes = json.dumps(manifest, ensure_ascii=False, indent=2).encode("utf-8")

    with tempfile.TemporaryDirectory(dir=out_dir.parent) as tmp:
        stage = Path(tmp)
        archive = stage / f"clannad-remake-{tag}.zip"
        with ZipFile(archive, "w", compression=ZIP_STORED) as zf:
            zf.writestr(ZipInfo("content.json"), meta_bytes)
            for rel, data in files_to_pack:
                zf.writestr(ZipInfo(rel), data)
        (stage / "content.json").write_bytes(meta_bytes)
        zip_hash = hashlib.file_digest(archive.open("rb"), "sha256").hexdigest()
        (stage / "SHA256SUMS.txt").write_text(
            f"{zip_hash}  {archive.name}\n{digest(meta_bytes)}  content.json\n",
            encoding="utf-8",
        )
        stage.rename(out_dir)
    print(f"Built {tag}: {len(operations)} operations -> {out_dir / f'clannad-remake-{tag}.zip'}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", default="main", choices=["main", "tomoyo-after", "hikari"])
    parser.add_argument("--revision", type=int, required=True)
    parser.add_argument("--min-engine", default=default_engine_version())
    parser.add_argument("--group", default="fix-1")
    parser.add_argument("--description", default="内容更新")
    parser.add_argument("--capability", action="append", default=[])
    parser.add_argument("--asset", action="append", default=[])
    parser.add_argument("--retract", action="append", default=[])
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    build(
        args.work,
        args.revision,
        args.min_engine,
        args.group,
        args.description,
        args.asset,
        args.retract,
        args.output,
        args.capability,
    )


if __name__ == "__main__":
    main()
