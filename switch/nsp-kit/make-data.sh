#!/usr/bin/env bash
# Builds the game data folder the slim NSP (and the .nro) reads from the SD card. Copy the
# folder's CONTENTS to sdmc:/switch/clannad-remake/data/ on your console. Linux or WSL, with git
# and Python 3.
#
#   ./make-data.sh [--out DIR] [--assets ASSETS_ROOT]
#       Packs a complete data folder into DIR (default ./data, about 4.8 GB). Without
#       ASSETS_ROOT only the needed asset files are fetched (sparse, depth 1) from
#       romfs-src/REPO at romfs-src/COMMIT into work/src (about 5.5 GB).
#
#   ./make-data.sh --update DIR [--assets ASSETS_ROOT]
#       DIR is an existing data folder, or the RomFS of an earlier full build
#       (nsp-kit/work/romfs). If its standard.idx still has the slot count this kit's program
#       needs, its banks (4.5 GB) are kept and only the files read whole at start-up (text/:
#       fonts, opening artwork, JSON) and ASSETS_VERSION are written. Fetches only those files
#       (about 300 MB) unless ASSETS_ROOT is given. Refuses an incompatible folder.
#
#   ASSETS_ROOT  an existing checkout of the game repository at romfs-src/COMMIT (the folder
#                that contains assets/).
# Environment: WORK=dir (default ./work).
# The folder contains the original CLANNAD assets: for your own console only, never share it.
set -euo pipefail
KIT=$(cd "$(dirname "$0")" && pwd)
OUT=$KIT/data
UPDATE=
ROOT=
while [ $# -gt 0 ]; do
    case "$1" in
        --out) OUT=${2:?--out needs a folder}; shift 2 ;;
        --update) UPDATE=${2:?--update needs a folder}; shift 2 ;;
        --assets) ROOT=${2:?--assets needs a folder}; shift 2 ;;
        -h|--help) sed -n '2,26p' "$0"; exit 0 ;;
        *) echo "error: unknown argument $1 (see ./make-data.sh --help)" >&2; exit 1 ;;
    esac
done
WORK=${WORK:-$KIT/work}
SRC=$KIT/romfs-src
COMMIT=$(cat "$SRC/COMMIT")
REPO=$(cat "$SRC/REPO")
command -v python3 >/dev/null || { echo "error: python3 is required" >&2; exit 1; }
mkdir -p "$WORK"

# fetch DIR PATTERN...: a sparse, depth-1 checkout of COMMIT holding only PATTERNs.
fetch() {
    local dir=$1; shift
    command -v git >/dev/null || { echo "error: git is required to fetch the assets" >&2; exit 1; }
    if [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null || true)" = "$COMMIT" ] \
        && [ "$(git -C "$dir" sparse-checkout list 2>/dev/null)" = "$(printf '%s\n' "$@")" ]; then
        return
    fi
    echo "==> fetching assets of $COMMIT from $REPO into $dir"
    rm -rf "$dir"
    git init -q "$dir"
    git -C "$dir" remote add origin "$REPO"
    git -C "$dir" sparse-checkout set --no-cone "$@"
    git -C "$dir" fetch --depth 1 --filter=blob:none origin "$COMMIT"
    git -C "$dir" checkout -q FETCH_HEAD
}

if [ -n "$UPDATE" ]; then
    [ -f "$UPDATE/standard.idx" ] || { echo "error: $UPDATE/standard.idx not found" >&2; exit 1; }
    if [ -z "$ROOT" ]; then
        if [ "$(git -C "$WORK/src" rev-parse HEAD 2>/dev/null || true)" = "$COMMIT" ]; then
            ROOT=$WORK/src   # the full checkout of this commit is already here
        else
            mapfile -t PATTERNS < <(sed -e '/^$/d' -e 's|^|/|' "$SRC/files.txt")
            fetch "$WORK/src-files" "${PATTERNS[@]}"
            ROOT=$WORK/src-files
        fi
    fi
    python3 "$SRC/pack_assets.py" --update "$UPDATE" --root "$ROOT" --list "$SRC/assets.txt" \
        --files "$SRC/files.txt" --commit "$COMMIT"
    DONE=$UPDATE
else
    if [ -z "$ROOT" ]; then
        fetch "$WORK/src" '/assets/' '!/assets/direction/opening-*-v5.json' '!/assets/story/opening-*-v5.json'
        ROOT=$WORK/src
    fi
    [ -d "$ROOT/assets" ] || { echo "error: $ROOT has no assets/ folder" >&2; exit 1; }
    echo "==> packing the data folder"
    python3 "$SRC/pack_assets.py" --root "$ROOT" --list "$SRC/assets.txt" --generated "$SRC" \
        --files "$SRC/files.txt" --commit "$COMMIT" --out "$OUT"
    DONE=$OUT
fi
echo "==> $DONE ($(du -sh "$DONE" | cut -f1))"
echo "    Copy everything inside it to sdmc:/switch/clannad-remake/data/ on your console"
echo "    (standard.idx, standard-*.bin, text/, audio/, ASSETS_VERSION)."
