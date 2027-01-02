"""Write the Switch game data folder: the asset banks in exactly the slot order build.rs
generated, the files the program reads whole (text/), and ASSETS_VERSION.

Same index format as the android_platform branch's packaging/android/assets.py ("CLN1", bank
count, then one (bank, offset, length) row of little-endian u32 per slot), without its WebP
transcode: PNG/JPEG stay as they are, so decoding on the Switch is unchanged.

The folder is either the full NSP's RomFS or sdmc:/switch/clannad-remake/data/ (slim NSP,
.nro). Modes:

  pack (default)  --root REPO --list assets.txt --generated DIR --files files.txt --out DIR
  --update DIR    refresh text/ (and ASSETS_VERSION) in a pack whose slot list and index
                  checksum match this kit; the commit that made the banks does not matter.
  --text-fingerprint  --root REPO --files files.txt: print the text/ fingerprint (build.rs
                  runs this, so the program and ASSETS_VERSION use one implementation).
"""
import json
import argparse
import hashlib
import shutil
import struct
from pathlib import Path

BANK_LIMIT = 512 * 1024 * 1024
# Read through clannad_remake::bundled_text! (src/asset_data.rs) by every build so far; used when
# no --files list is given (kits made before the list existed).
DEFAULT_FILES = [
    "assets/story/opening.json",
    "assets/direction/opening.json",
]
MANIFEST = "ASSETS_VERSION"


def fnv1a64(data: bytes) -> int:
    """Same as build.rs: the program compares it with the manifest's list=."""
    h = 0xCBF29CE484222325
    for byte in data:
        h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def canonical_slot_path(path: str) -> str:
    """Canonical spelling for the fingerprint; must match build.rs exactly."""
    text = path.strip().replace("\\", "/")
    while "//" in text:
        text = text.replace("//", "/")
    while text.startswith("./"):
        text = text[2:]
    at = text.rfind("/out/")
    if at >= 0 and ("target/" in text[:at] or text.startswith("target/")):
        return "@OUT/" + text[at + len("/out/"):]
    return text


def list_fingerprint(list_path: Path) -> int:
    canonical = "".join(canonical_slot_path(line) + "\n" for line in read_list(list_path))
    return fnv1a64(canonical.encode())


def text_fingerprint(root: Path, files) -> str:
    """Fingerprint of the text/ sources (story/direction JSON, fonts, ...), as 16 hex digits.

    The program has the same value built in (build.rs runs --text-fingerprint) and compares it
    with ASSETS_VERSION's text=, so an old text/ next to a new program is refused at start-up
    instead of crashing later. Hashes the repository files (CRLF folded to LF for JSON, so a
    Windows checkout agrees), not the minified copies, so this stays cheap and deterministic.
    """
    total = hashlib.sha256()
    for name in files:
        data = (root / name).read_bytes()
        if name.endswith(".json"):
            data = data.replace(b"\r\n", b"\n")
        total.update(name.encode() + b"\0" + hashlib.sha256(data).hexdigest().encode() + b"\n")
    return total.hexdigest()[:16]


def read_list(path: Path):
    lines = [line for line in path.read_text().splitlines() if line]
    for line in lines:
        entry = Path(line)
        if entry.is_absolute() or ".." in entry.parts:
            raise SystemExit(f"Unexpected nonportable asset path: {line}")
        if line.startswith("assets/audio/") and entry.suffix != ".json" and line != "assets/audio/menu-hover.wav":
            raise SystemExit(f"Original audio must come from the player's installation: {line}")
    return lines


def slot_paths(args):
    paths = []
    for line in read_list(args.list):
        if line.startswith("@OUT/"):
            if not args.generated:
                raise SystemExit("--generated is required for @OUT/ entries")
            paths.append(args.generated / line[len("@OUT/"):])
        else:
            path = Path(line)
            paths.append(path if path.is_absolute() else args.root / path)
    return paths


def write_banks(paths, out: Path):
    missing = [p for p in paths if not p.is_file()]
    if missing:
        raise SystemExit(f"{len(missing)} assets missing, e.g. {missing[0]}")
    out.mkdir(parents=True, exist_ok=True)
    (out / MANIFEST).unlink(missing_ok=True)
    for old in out.glob("standard-*.bin"):
        old.unlink()
    entries = bytearray()
    seen = {}
    banks = []
    bank = None
    try:
        for path in paths:
            data = path.read_bytes()
            digest = hashlib.sha256(data).digest()
            if digest not in seen:
                if bank is None or bank.tell() + len(data) > BANK_LIMIT:
                    if bank:
                        bank.close()
                    banks.append(out / f"standard-{len(banks)}.bin")
                    bank = banks[-1].open("wb")
                seen[digest] = struct.pack("<III", len(banks) - 1, bank.tell(), len(data))
                bank.write(data)
            entries.extend(seen[digest])
    finally:
        if bank:
            bank.close()
    (out / "standard.idx").write_bytes(struct.pack("<4sI", b"CLN1", len(banks)) + entries)
    total = sum(p.stat().st_size for p in banks)
    print(f"{len(paths)} asset slots, {len(seen)} unique payloads, {len(banks)} banks, {total:,} bytes")


def check_index(out: Path, list_path: Path, commit: str = "unknown"):
    """Whether out's banks fit this kit: same slot list and index checksum. The commit that made
    them is provenance only (the program does not compare it either), so --update can refresh
    text/ for a newer program without repacking gigabytes of banks."""
    manifest = out / MANIFEST
    if not manifest.is_file():
        raise SystemExit("Missing ASSETS_VERSION; run make-data.sh without --update to rebuild")
    version = dict(line.split("=", 1) for line in manifest.read_text().splitlines() if "=" in line)
    fingerprint = f"{list_fingerprint(list_path):016x}"
    if version.get("format") != "1" or version.get("list") != fingerprint:
        raise SystemExit("Incompatible asset version (slot list differs); "
                         "run make-data.sh without --update to rebuild")
    slots = len(read_list(list_path))
    idx = out / "standard.idx"
    if not idx.is_file():
        raise SystemExit(f"{idx} not found")
    data = idx.read_bytes()
    if version.get("standard_idx_sha256") != hashlib.sha256(data).hexdigest():
        raise SystemExit("Asset index checksum mismatch; rebuild the data folder")
    if data[:4] != b"CLN1" or len(data) < 8:
        raise SystemExit(f"{idx}: not a CLN1 index")
    found = (len(data) - 8) // 12
    if len(data) != 8 + slots * 12:
        raise SystemExit(
            f"{idx} has {found} slots, this kit's program needs {slots}: the folder is from an "
            "incompatible version; run make-data.sh without --update to rebuild it")
    banks = struct.unpack_from("<I", data, 4)[0]
    lengths = []
    for i in range(banks):
        bank = out / f"standard-{i}.bin"
        if not bank.is_file():
            raise SystemExit(f"{bank} is missing")
        lengths.append(bank.stat().st_size)
    for row in range(slots):
        b, start, length = struct.unpack_from("<III", data, 8 + row * 12)
        if b >= banks or start + length > lengths[b]:
            raise SystemExit(f"slot {row} lies outside standard-{b}.bin (truncated copy?)")
    print(f"{idx}: {slots} slots in {banks} banks, compatible")


def copy_files(root: Path, files, out: Path):
    for name in files:
        src = root / name
        if not src.is_file():
            raise SystemExit(f"{src} missing")
        dest = out / "text" / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        if src.suffix == ".json":
            # Minified: the Switch reads and parses these at start-up (story/opening.json is
            # 52 MB pretty-printed, 35 MB minified). Keep the trailing newline the repo
            # files end with: the direction score's fingerprint hashes the raw text
            # (Director::parse), and dropping it fingerprinted a score identical to
            # upstream's as an unknown revision, orphaning Switch saves. The parser
            # now normalises a missing newline too; keep both sides in agreement.
            with src.open(encoding="utf-8") as f:
                data = json.load(f)
            text = json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode("utf-8") + b"\n"
            dest.write_bytes(text)
        else:
            shutil.copyfile(src, dest)
    print(f"{len(files)} files in text/")


def write_manifest(out: Path, list_path: Path, files, commit: str, mode: str, root: Path = None):
    slots = len(read_list(list_path))
    idx = (out / "standard.idx").read_bytes()
    text = text_fingerprint(root, files) if root else "none"
    lines = [
        "format=1",
        f"commit={commit}",
        f"slots={slots}",
        f"list={list_fingerprint(list_path):016x}",
        f"files={len(files)}",
        f"standard_idx_sha256={hashlib.sha256(idx).hexdigest()}",
        f"text={text}",
        f"made_by={mode}",
    ]
    (out / MANIFEST).write_text("\n".join(lines) + "\n")
    print(f"{out / MANIFEST}: commit {commit}, list {lines[3][5:]}, text {text}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, help="repository checkout holding assets/")
    parser.add_argument("--list", type=Path, help="assets.txt (slot order)")
    parser.add_argument("--generated", type=Path,
                        help="folder holding tv-ending/ from switch/scripts/build.sh")
    parser.add_argument("--files", type=Path,
                        help="files.txt: files the program reads whole (copied under text/)")
    parser.add_argument("--commit", default="unknown", help="asset commit, recorded in ASSETS_VERSION")
    parser.add_argument("--out", type=Path, help="output folder (pack mode)")
    parser.add_argument("--update", type=Path, metavar="DIR",
                        help="existing data folder: keep its banks, add text/ files and ASSETS_VERSION")
    parser.add_argument("--text-fingerprint", action="store_true",
                        help="print the text/ fingerprint of --root/--files and exit")
    args = parser.parse_args()
    files = read_list(args.files) if args.files else DEFAULT_FILES
    if args.text_fingerprint:
        if not args.root:
            raise SystemExit("--root is required")
        print(text_fingerprint(args.root, files))
        return
    if not args.list:
        raise SystemExit("--list is required")

    if args.update:
        out = args.update
        check_index(out, args.list, args.commit)
        if not args.root:
            raise SystemExit("--root is required to copy the text/ files")
        copy_files(args.root, files, out)
        write_manifest(out, args.list, files, args.commit, "update", args.root)
        return

    if not (args.out and args.root):
        raise SystemExit("--root and --out are required")
    write_banks(slot_paths(args), args.out)
    copy_files(args.root, files, args.out)
    write_manifest(args.out, args.list, files, args.commit, "pack", args.root)


if __name__ == "__main__":
    main()
