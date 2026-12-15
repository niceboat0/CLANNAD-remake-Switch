"""Validate the HOME-menu icon and the NSP logo section files.

qlaunch is picky about the control icon: it wants a plain 256x256 baseline
JPEG with a JFIF APP0 header first and no comment/EXIF segments. An icon
ffmpeg wrote with its usual Lavc COM segment (and full-range yuvj) can be
refused, leaving a blank tile. The logo section likewise wants exactly
NintendoLogo.png 160x40 RGBA and StartupMovie.gif 256x80.

Usage:
  check_icon.py icon ICON.jpg          exit 1 with a reason when it is off-spec
  check_icon.py normalize-icon ICON.jpg
                                       rewrite in place: drop COM/APP1 and put a
                                       JFIF APP0 first (ffmpeg's mjpeg encoder
                                       writes no APP0, and bitexact drops its
                                       Lavc COM comment)
  check_icon.py logo DIR               same for NintendoLogo.png + StartupMovie.gif
"""
import struct
import sys
from pathlib import Path


def jpeg_problems(data: bytes):
    problems = []
    if len(data) < 4 or data[:2] != b"\xff\xd8":
        return ["not a JPEG (no SOI marker)"]
    # The first segment after SOI must be the JFIF APP0.
    if data[2:4] != b"\xff\xe0" or data[6:11] != b"JFIF\x00":
        problems.append("first segment is not a JFIF APP0 header")
    i = 2
    sof = None
    while i + 3 < len(data):
        if data[i] != 0xFF:
            problems.append(f"lost segment sync at byte {i}")
            break
        marker = data[i + 1]
        if marker == 0xD9:  # EOI
            break
        if marker == 0x01 or 0xD0 <= marker <= 0xD8:
            i += 2
            continue
        length = struct.unpack_from(">H", data, i + 2)[0]
        if length < 2 or i + 2 + length > len(data):
            problems.append(f"segment 0xFF{marker:02X} overruns the file")
            break
        if marker == 0xFE:
            problems.append("COM segment present (encoder comment); qlaunch may refuse it")
        elif marker == 0xE1:
            problems.append("APP1 segment present (EXIF/XMP); qlaunch may refuse it")
        elif marker in (0xC0, 0xC1, 0xC2):
            sof = (marker, data[i + 4], struct.unpack_from(">HH", data, i + 5),
                   data[i + 9], data[i + 10:i + 2 + length])
        elif marker == 0xDA:  # SOS: entropy data follows, stop scanning
            break
        i += 2 + length
    if sof is None:
        problems.append("no SOF segment found")
    else:
        marker, precision, (height, width), components, sampling = sof
        if marker != 0xC0:
            problems.append(f"not baseline DCT (SOF marker 0xFF{marker:02X})")
        if (width, height) != (256, 256):
            problems.append(f"icon is {width}x{height}, want 256x256")
        if precision != 8 or components != 3:
            problems.append(f"precision {precision}, {components} components; want 8-bit, 3")
        elif sampling[1] != 0x22:
            problems.append(f"luma sampling 0x{sampling[1]:02X}, want 0x22 (4:2:0)")
    return problems


def png_problems(data: bytes, want_w: int, want_h: int):
    if len(data) < 33 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        return ["not a PNG with an IHDR first chunk"]
    width, height = struct.unpack_from(">II", data, 16)
    depth, colour = data[24], data[25]
    problems = []
    if (width, height) != (want_w, want_h):
        problems.append(f"{width}x{height}, want {want_w}x{want_h}")
    if depth != 8 or colour != 6:
        problems.append(f"bit depth {depth}, colour type {colour}; want 8-bit RGBA (type 6)")
    return problems


def gif_problems(data: bytes, want_w: int, want_h: int):
    if len(data) < 13 or data[:6] not in (b"GIF87a", b"GIF89a"):
        return ["not a GIF"]
    width, height = struct.unpack_from("<HH", data, 6)
    if (width, height) != (want_w, want_h):
        return [f"{width}x{height}, want {want_w}x{want_h}"]
    return []


def check(label: str, path: Path, problems) -> bool:
    if not path.is_file():
        print(f"error: {label}: {path} not found", file=sys.stderr)
        return False
    found = problems(path.read_bytes())
    for problem in found:
        print(f"error: {label}: {path}: {problem}", file=sys.stderr)
    return not found


JFIF_APP0 = b"\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00"


def normalize_icon(path: Path) -> bool:
    data = path.read_bytes()
    if len(data) < 4 or data[:2] != b"\xff\xd8":
        print(f"error: icon: {path}: not a JPEG (no SOI marker)", file=sys.stderr)
        return False
    out = bytearray(data[:2])
    out += JFIF_APP0
    i = 2
    while i + 3 < len(data):
        if data[i] != 0xFF:
            print(f"error: icon: {path}: lost segment sync at byte {i}", file=sys.stderr)
            return False
        marker = data[i + 1]
        if marker == 0xDA:  # SOS: copy the rest verbatim
            out += data[i:]
            i = len(data)
            break
        if marker == 0x01 or 0xD0 <= marker <= 0xD9:
            out += data[i:i + 2]
            i += 2
            continue
        length = struct.unpack_from(">H", data, i + 2)[0]
        if length < 2 or i + 2 + length > len(data):
            print(f"error: icon: {path}: segment overruns the file", file=sys.stderr)
            return False
        # Drop COM, APP1 (EXIF/XMP) and any existing APP0 (replaced above).
        if marker not in (0xFE, 0xE1, 0xE0):
            out += data[i:i + 2 + length]
        i += 2 + length
    path.write_bytes(bytes(out))
    return check("icon", path, jpeg_problems)


def main() -> int:
    if len(sys.argv) != 3 or sys.argv[1] not in ("icon", "logo", "normalize-icon"):
        print(__doc__, file=sys.stderr)
        return 2
    mode, target = sys.argv[1], Path(sys.argv[2])
    if mode == "normalize-icon":
        ok = normalize_icon(target)
    elif mode == "icon":
        ok = check("icon", target, jpeg_problems)
    else:
        ok = check("NintendoLogo.png", target / "NintendoLogo.png",
                   lambda d: png_problems(d, 160, 40))
        ok = check("StartupMovie.gif", target / "StartupMovie.gif",
                   lambda d: gif_problems(d, 256, 80)) and ok
    if ok:
        print(f"{mode} ok: {target}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
