#!/usr/bin/env bash
# Packs the game data the Switch build reads into one folder:
#   standard.idx + standard-N.bin  every asset slot, in the order build.rs assigned (banks of at
#                                  most 512 MiB, so they also fit a FAT32 SD card)
#   text/assets/...                files read whole at start-up (fonts, opening artwork, JSON)
#   ASSETS_VERSION                 commit and slot-list fingerprint, checked at start-up
# Usage (from the repository root, after switch/scripts/build.sh): switch/scripts/make-romfs.sh [OUT]
#   OUT  default switch/build/romfs. Copy its contents to sdmc:/switch/clannad-remake/data/
#        (slim NSP, .nro), or use it as the RomFS of a full NSP (make-nsp.sh --full).
# Player-owned original resources are prepared separately with prepare-original.py.
set -euo pipefail
. "$(dirname "$0")/env.sh"
cd "$SWITCH_DIR/.."
OUT=${1:-$SWITCH_BUILD/romfs}
[ -f "$SWITCH_BUILD/assets.txt" ] || { echo "error: run switch/scripts/build.sh first" >&2; exit 1; }
python3 "$SWITCH_DIR/scripts/pack_assets.py" --root . --list "$SWITCH_BUILD/assets.txt" \
    --generated "$SWITCH_BUILD" --files "$SWITCH_BUILD/files.txt" \
    --commit "$(git rev-parse HEAD 2>/dev/null || echo unknown)" --out "$OUT"
du -sh "$OUT"
