#!/usr/bin/env bash
# Assembles the "nsp-kit": everything needed to make an installable CLANNAD NSP on the player's
# own machine with their own console keys. Run after switch/scripts/build.sh (devkitPro's
# elf2nso and npdmtool, Python 3, FFmpeg).
#   nsp-kit/exefs/main, main.npdm   the game (NSO) and its process metadata
#   nsp-kit/control/                control.nacp + icon_<Language>.dat for all 16 languages
#   nsp-kit/diag/                   launch diagnostics for make-nsp.sh --diag: libnx-template.npdm,
#                                   canary (a minimal libnx NSO), logo/ (generated, not Nintendo's)
#   nsp-kit/scripts/                make_nacp.py, patch_npdm.py (variants with other title IDs)
#   nsp-kit/romfs-src/              how to build the game data folder: assets.txt (slot order),
#                                   files.txt (files read whole, under text/), tv-ending/ (the
#                                   film build.rs cut), pack_assets.py, REPO and COMMIT of the
#                                   assets to fetch
#   nsp-kit/make-nsp.sh             ./make-nsp.sh /path/to/prod.keys: slim NSP (program only;
#                                   data on the SD card). --full: data in the RomFS.
#   nsp-kit/make-data.sh            the SD card data folder (or --update an existing one)
#   nsp-kit/hacbrewpack             optional; CI builds it from source (HACBREWPACK=path)
# The kit holds no console keys and no original assets: the data is built locally.
# Usage (from the repository root): switch/scripts/make-nsp-kit.sh [OUT]
set -euo pipefail
. "$(dirname "$0")/env.sh"
cd "$SWITCH_DIR/.."
OUT=${1:-$SWITCH_BUILD/nsp-kit}
TID=${TITLE_ID:-01004C414E4E0000}
VERSION=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)}
[ -f "$SWITCH_BUILD/clannad-remake.elf" ] || { echo "error: run switch/scripts/build.sh first" >&2; exit 1; }

rm -rf "$OUT" && mkdir -p "$OUT/exefs" "$OUT/control" "$OUT/romfs-src" "$OUT/diag/logo" "$OUT/scripts"
elf2nso "$SWITCH_BUILD/clannad-remake.elf" "$OUT/exefs/main"
npdmtool "$SWITCH_DIR/npdm.json" "$OUT/exefs/main.npdm"
# Launch diagnostics (switch/README.md, "NSP 无法启动"): the libnx/hacBrewPack template npdm, ...
npdmtool "$SWITCH_DIR/npdm-libnx.json" "$OUT/diag/libnx-template.npdm"
# ... a minimal libnx program packed the same way ...
CANARY=$SWITCH_BUILD/canary
mkdir -p "$CANARY"
"$DEVKITPRO/devkitA64/bin/aarch64-none-elf-gcc" -O2 -Wall -march=armv8-a+crc+crypto -mtune=cortex-a57 \
    -mtp=soft -fPIE -D__SWITCH__ -I"$DEVKITPRO/libnx/include" "$SWITCH_DIR/canary/canary.c" \
    -specs="$DEVKITPRO/libnx/switch.specs" -L"$DEVKITPRO/libnx/lib" -lnx -o "$CANARY/canary.elf"
elf2nso "$CANARY/canary.elf" "$OUT/diag/canary"
# ... and a logo section made from scratch (plain shapes; Nintendo's own logo files are not
# redistributable). NintendoLogo.png 160x40 RGBA PNG (top left while loading), StartupMovie.gif
# 256x80 animated GIF (bottom right).
ffmpeg -loglevel error -y -f lavfi -i "color=c=0x20283c:s=160x40" \
    -vf "drawbox=x=4:y=4:w=152:h=32:color=0xd8e4f4:t=2,drawbox=x=12:y=14:w=136:h=12:color=0x8fb3e0:t=fill,format=rgba" \
    -frames:v 1 "$OUT/diag/logo/NintendoLogo.png"
ffmpeg -loglevel error -y -f lavfi -i "color=c=0x20283c:s=256x80:r=8:d=1" \
    -vf "drawbox=x='8+t*192':y=28:w=48:h=24:color=0x8fb3e0:t=fill,split[a][b];[a]palettegen=max_colors=16[p];[b][p]paletteuse" \
    -loop 0 "$OUT/diag/logo/StartupMovie.gif"
cp "$SWITCH_DIR/scripts/make_nacp.py" "$SWITCH_DIR/scripts/patch_npdm.py" \
    "$SWITCH_DIR/scripts/check_icon.py" "$OUT/scripts/"
# The control icon must be the plain JFIF qlaunch accepts; fail the kit build
# here rather than shipping a blank HOME tile (see check_icon.py).
python3 "$SWITCH_DIR/scripts/check_icon.py" icon "$SWITCH_BUILD/icon.jpg"
python3 "$SWITCH_DIR/scripts/check_icon.py" logo "$OUT/diag/logo"
python3 "$SWITCH_DIR/scripts/make_nacp.py" --title-id "$TID" --version "$VERSION" \
    --out "$OUT/control/control.nacp"
# 256x256 baseline JPEG without metadata; the same picture for every language slot.
for lang in AmericanEnglish BritishEnglish Japanese French German LatinAmericanSpanish Spanish \
    Italian Dutch CanadianFrench Portuguese Russian Korean TraditionalChinese SimplifiedChinese \
    BrazilianPortuguese; do
    cp "$SWITCH_BUILD/icon.jpg" "$OUT/control/icon_$lang.dat"
done

cp "$SWITCH_BUILD/assets.txt" "$OUT/romfs-src/assets.txt"
cp "$SWITCH_BUILD/files.txt" "$OUT/romfs-src/files.txt"
cp -r "$SWITCH_BUILD/tv-ending" "$OUT/romfs-src/tv-ending"
cp "$SWITCH_DIR/scripts/pack_assets.py" "$OUT/romfs-src/"
cp "$SWITCH_DIR/scripts/prepare-original.py" "$OUT/"
python3 "$SWITCH_DIR/scripts/prepare-original.py" --write-list "$OUT/original-files.txt"
echo "${ASSET_REPO:-https://github.com/niceboat0/CLANNAD-remake-Switch.git}" > "$OUT/romfs-src/REPO"
echo "${ASSET_COMMIT:-$(git rev-parse HEAD)}" > "$OUT/romfs-src/COMMIT"
echo "$TID" > "$OUT/TITLE_ID"
echo "$VERSION" > "$OUT/VERSION"
cp "$SWITCH_DIR/nsp-kit/make-nsp.sh" "$SWITCH_DIR/nsp-kit/make-data.sh" \
    "$SWITCH_DIR/nsp-kit/README.txt" "$OUT/"
chmod +x "$OUT/make-nsp.sh" "$OUT/make-data.sh"
if [ -n "${HACBREWPACK:-}" ]; then cp "$HACBREWPACK" "$OUT/hacbrewpack"; fi
du -sh "$OUT" "$OUT/exefs" "$OUT/romfs-src"
