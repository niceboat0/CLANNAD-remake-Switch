"""Prepare player-owned CLANNAD resources on a PC for the Switch SD card.

  prepare-original.py GAME DEST
      Copy the player's CLANNAD original resources into DEST (SD card original/).

  prepare-original.py --tomoyo-opening GAME DEST
      Convert the player's Tomoyo After mov/op00.mpg into DEST for the SD card
      switch/clannad-remake/tomoyo-opening/ directory. The Switch has no FFmpeg.
"""
import argparse
import json
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path


def required_files():
    here = Path(__file__).resolve().parent
    manifest = here / "original-files.txt"
    if manifest.exists():
        return manifest.read_text(encoding="utf-8").splitlines()
    entries = json.loads((here.parents[1] / "assets/audio/provenance.json").read_text(encoding="utf-8"))
    return sorted({e["source_audio"] for e in entries
                   if e["source_audio"].lower().endswith((".nwa", ".ovk", ".wmv"))})


def frames(movie, output, count, size, fps, skip=0):
    # Off-device conversion for the player's own SD card. Never part of RomFS.
    with tempfile.TemporaryDirectory(dir=output.parent) as folder:
        cmd = ["ffmpeg", "-nostdin", "-v", "error", "-threads", "2"]
        if skip:
            cmd.extend(["-skip_initial_bytes", str(skip), "-f", "ogg"])
        subprocess.run([*cmd, "-i", str(movie), "-map", "0:v:0", "-an", "-vf",
                        f"scale={size},fps={fps},tpad=stop_mode=clone:stop_duration=1",
                        "-frames:v", str(count), "-q:v", "3", "-threads", "2",
                        str(Path(folder) / "%05d.jpg")], check=True)
        with output.open("xb") as out:
            out.write(b"CLMF" + struct.pack("<I", count))
            out.seek(8 + count * 4)
            lengths = []
            for i in range(1, count + 1):
                data = (Path(folder) / f"{i:05d}.jpg").read_bytes()
                if not 0 < len(data) <= 4 << 20:
                    raise ValueError(f"影片帧无效 {movie.name} #{i}")
                lengths.append(len(data))
                out.write(data)
            out.seek(8)
            out.write(struct.pack(f"<{count}I", *lengths))


TOMOYO_OPENING_FRAMES = 5167


def opening_sizes(blob):
    """Frame lengths using the same FFD9FFD8 boundary rule as the game's import."""
    sizes = []
    start = 0
    index = 0
    while True:
        found = blob.find(b"\xff\xd9\xff\xd8", index)
        if found < 0:
            break
        sizes.append(found + 2 - start)
        start = found + 2
        index = found + 4
    sizes.append(len(blob) - start)
    return sizes


def validate_tomoyo_opening(video, wav):
    if not video.startswith(b"\xff\xd8") or not video.endswith(b"\xff\xd9"):
        raise ValueError("片头影片不是完整的 MJPEG 流")
    sizes = opening_sizes(video)
    if len(sizes) != TOMOYO_OPENING_FRAMES:
        raise ValueError(
            f"片头帧数不正确：需要 {TOMOYO_OPENING_FRAMES} 帧，实际 {len(sizes)} 帧；"
            "请确认输入是《智代 After》RealLive 版的 mov/op00.mpg"
        )
    offset = 0
    for index, size in enumerate(sizes, 1):
        if size < 4:
            raise ValueError(f"片头第 {index} 帧长度无效")
        frame = video[offset:offset + size]
        if len(frame) != size or not frame.startswith(b"\xff\xd8") or not frame.endswith(b"\xff\xd9"):
            raise ValueError(f"片头第 {index} 帧 JPEG 标记无效")
        offset += size
    if offset != len(video):
        raise ValueError("片头索引与影片长度不一致")
    if len(wav) < 12 or not wav.startswith(b"RIFF") or wav[8:12] != b"WAVE":
        raise ValueError("片头音轨不是有效的 WAV 文件")
    return sizes


def prepare_tomoyo_opening(game, dest):
    """Convert the player's Tomoyo After OP00 on a PC for offline SD-card import."""
    game = game.resolve(strict=True)
    dest = dest.resolve()
    if not game.is_dir() or dest == game or game in dest.parents:
        raise ValueError("请选择《智代 After》原版安装目录，并在该目录之外指定输出位置")
    if dest.exists():
        raise ValueError(f"输出位置已经存在，请指定新的文件夹：{dest}")
    movies = sorted(p for p in game.rglob("*")
                    if p.is_file() and not p.is_symlink() and p.name.casefold() == "op00.mpg")
    if not movies:
        raise ValueError("找不到《智代 After》原版片头 mov/op00.mpg")
    if len(movies) > 1:
        raise ValueError(f"找到多份 op00.mpg，请只指定单份原版游戏目录（例如 {movies[0]}）")
    source = movies[0]
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as folder:
        stage = Path(folder) / "tomoyo-opening"
        stage.mkdir()
        video_out = stage / "op00.mjpg"
        wav_out = stage / "op00.wav"
        base = ["ffmpeg", "-y", "-v", "error", "-nostdin",
                "-c:v", "mpeg1video", "-c:a", "mp2", "-i", str(source)]
        subprocess.run(
            [*base, "-map", "0:v:0", "-vf", "fps=30", "-c:v", "mjpeg",
             "-threads", "2", "-q:v", "2", "-f", "mjpeg", str(video_out)],
            check=True,
        )
        subprocess.run(
            [*base, "-map", "0:a:0", "-c:a", "pcm_s16le", str(wav_out)],
            check=True,
        )
        sizes = validate_tomoyo_opening(video_out.read_bytes(), wav_out.read_bytes())
        (stage / "op00.sizes").write_text("".join(f"{size}\n" for size in sizes),
                                         encoding="utf-8")
        stage.rename(dest)
    print(f"《智代 After》片头已准备好：{dest}（{len(sizes)} 帧）。"
          "请把该文件夹复制到 SD 卡的 switch/clannad-remake/tomoyo-opening/。")


def prepare(game, dest, required):
    game = game.resolve(strict=True)
    dest = dest.resolve()
    if not game.is_dir() or dest == game or game in dest.parents:
        raise ValueError("请选择原版安装目录，并在该目录之外指定输出位置")
    if dest.exists():
        raise ValueError(f"输出位置已经存在，请指定新的文件夹：{dest}")
    required = [*required, "mov/SZZC.omv", *(f"dat/text{i:02}.dbs" for i in range(21))]
    names = {Path(name).name.casefold(): Path(name) for name in required}
    found = {}
    art = []
    for path in game.rglob("*"):
        key = path.name.casefold()
        if path.is_symlink() or not path.is_file():
            continue
        if key in names:
            if key in found:
                raise ValueError(f"找到多份 {path.name}，请选择单份原版游戏目录")
            found[key] = path
        elif path.suffix.lower() == ".g00":
            art.append(path)
    missing = names.keys() - found.keys()
    if missing:
        raise ValueError(f"缺少 {len(missing)} 个原版文件，例如 {min(missing)}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        staging = Path(tmp) / "original"
        for key, relative in names.items():
            target = staging / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            if key == "szzc.omv":
                with found[key].open("rb") as src:
                    offset = src.read(1 << 20).find(b"OggS\0\x02")
                if offset < 0:
                    raise ValueError("回忆影片格式不支持")
                frames(found[key], target.with_suffix(".clmf"), 7200, "640:480", "30", offset)
            elif relative.suffix.lower() == ".wmv":
                frames(found[key], target.with_suffix(".clmf"), 4566, "960:720", "30000/1001")
                subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(found[key]),
                                "-map", "0:a:0", "-vn", "-ac", "2", "-ar", "48000",
                                "-c:a", "pcm_s16le", str(target.with_suffix(".wav"))], check=True)
            else:
                shutil.copyfile(found[key], target)
        for path in art:
            target = staging / "art" / path.relative_to(game)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)
        exe = game / "SiglusEngine_Steam.exe"
        save_dirs = [game / name for name in ("savedata_zh", "SAVEDATA")]
        # A savedata_zh folder from a different device can be added later.
        if exe.is_file():
            shutil.copyfile(exe, staging / exe.name)
            # Only the player's local export needs the scene version check.
            scene = game / "SceneZH.pck"
            if scene.is_file():
                shutil.copyfile(scene, staging / scene.name)
            for folder in save_dirs:
                if not (folder / "global.sav").is_file():
                    continue
                output = staging / folder.name
                output.mkdir(exist_ok=True)
                for save in folder.iterdir():
                    if save.is_file() and (save.name in ("global.sav", "read.sav")
                            or (save.suffix == ".sav" and len(save.stem) == 4
                                and save.stem.isascii() and save.stem.isdecimal())):
                        shutil.copyfile(save, output / save.name)
            cg = game / "dat" / "mode.cgm"
            if cg.is_file():
                (staging / "dat").mkdir(exist_ok=True)
                shutil.copyfile(cg, staging / "dat" / cg.name)
        staging.rename(dest)
    print(f"原版资源已准备好：{dest}（{len(found)} 个原版源文件，{len(art)} 张原版美术）")


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("game", type=Path, nargs="?")
    parser.add_argument("destination", type=Path, nargs="?")
    parser.add_argument("--write-list", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--tomoyo-opening", action="store_true",
                        help="把《智代 After》原版 mov/op00.mpg 转成 SD 卡离线片头文件")
    args = parser.parse_args()
    if args.write_list:
        if args.tomoyo_opening:
            parser.error("--write-list 不能与 --tomoyo-opening 同时使用")
        required = required_files()
        args.write_list.write_text("\n".join(required) + "\n", encoding="utf-8")
    elif args.tomoyo_opening:
        if not (args.game and args.destination):
            parser.error("--tomoyo-opening 需要《智代 After》原版游戏目录和输出目录")
        try:
            prepare_tomoyo_opening(args.game, args.destination)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            parser.exit(1, f"{error}\n")
    elif args.game and args.destination:
        try:
            prepare(args.game, args.destination, required_files())
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            parser.exit(1, f"{error}\n")
    else:
        parser.error("需要原版游戏安装目录和输出目录（或使用 --tomoyo-opening）")


if __name__ == "__main__":
    main()
