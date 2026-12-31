#!/usr/bin/env bash
# Builds the Switch homebrew: switch/build/clannad-remake.nro (and .elf).
# Usage (from the repository root): switch/scripts/build.sh
# Needs devkitPro (devkitA64, libnx, switch-mesa, switch-libdrm_nouveau, switch-tools), the pinned
# nightly Rust with rust-src, Node.js, Python 3 and FFmpeg (build.rs prepares the ending film),
# and the full assets/ tree (build.rs indexes every asset; nothing is embedded).
set -euo pipefail
. "$(dirname "$0")/env.sh"
cd "$SWITCH_DIR/.."
python3 tools/verify_audio_policy.py --source .

"$SWITCH_DIR/scripts/prepare-std.sh"
make -s -C "$SWITCH_DIR/nxshim" OUT="$SWITCH_BUILD/nxshim"

# The Cargo config, with this checkout's paths.
mkdir -p "$SWITCH_BUILD"
sed -e "s|@SWITCH_DIR@|$SWITCH_DIR|g" -e "s|@SWITCH_BUILD@|$SWITCH_BUILD|g" \
    -e "s|@DEVKITPRO@|$DEVKITPRO|g" \
    "$SWITCH_DIR/cargo-config.toml" > "$SWITCH_BUILD/cargo-config.toml"

PROFILE=${PROFILE:-release}
# The commit shown by the start-up data check (src/asset_data.rs).
export CLANNAD_BUILD_COMMIT=${CLANNAD_BUILD_COMMIT:-$(git rev-parse --short=12 HEAD 2>/dev/null || echo unknown)}
CLANNAD_ASSET_LIST="$SWITCH_BUILD/assets.txt" CLANNAD_FILE_LIST="$SWITCH_BUILD/files.txt" \
cargo +"$RUST_TOOLCHAIN" build --profile "$PROFILE" \
    --config "$SWITCH_BUILD/cargo-config.toml" --bin clannad-remake "$@"
OUT_TARGET=target/aarch64-nintendo-switch-newlib/$PROFILE
cp "$OUT_TARGET/clannad-remake.elf" "$SWITCH_BUILD/clannad-remake.elf"

# The slot list, the text/ file list and the ending film build.rs cut with FFmpeg, for
# pack_assets.py (newest build of this profile).
# Cargo's build-dir layout differs between versions (build/<pkg>-<hash>/out or
# build/<pkg>/<hash>/out), so look the file up instead of globbing one layout.
LIST=$(find target -path "*/$PROFILE/build/*" -name horizon-assets.txt -printf '%T@ %p\n' \
    | sort -n | tail -n1 | cut -d' ' -f2-)
[ -n "$LIST" ] || { echo "error: build.rs wrote no horizon-assets.txt under target/" >&2; exit 1; }
rm -rf "$SWITCH_BUILD/tv-ending"
cp -r "$(dirname "$LIST")/tv-ending" "$SWITCH_BUILD/tv-ending"
cp "$LIST" "$SWITCH_BUILD/assets.txt"
cp "$(dirname "$LIST")/horizon-files.txt" "$SWITCH_BUILD/files.txt"

# Home-menu icon (256x256 JPEG) and metadata. qlaunch wants a plain baseline
# JFIF: APP0 first, limited-range yuv420p, and no COM/EXIF segments. The old
# yuvj420p encode carried ffmpeg's Lavc COM comment and full-range colour,
# which qlaunch can refuse (blank tile); bitexact drops the comment, and
# normalize-icon inserts the JFIF APP0 ffmpeg's mjpeg encoder never writes.
VERSION=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)}
ffmpeg -loglevel error -y -i "$SWITCH_DIR/assets/home-icon.png" -map_metadata -1 \
    -fflags +bitexact -flags:v +bitexact \
    -vf "scale=256:256:out_range=tv,format=yuv420p" -q:v 2 -frames:v 1 "$SWITCH_BUILD/icon.jpg"
python3 "$SWITCH_DIR/scripts/check_icon.py" normalize-icon "$SWITCH_BUILD/icon.jpg"
nacptool --create "CLANNAD" "Murongxin (Switch port)" "$VERSION" "$SWITCH_BUILD/clannad-remake.nacp"
elf2nro "$SWITCH_BUILD/clannad-remake.elf" "$SWITCH_BUILD/clannad-remake.nro" \
    --icon="$SWITCH_BUILD/icon.jpg" --nacp="$SWITCH_BUILD/clannad-remake.nacp"
ls -la "$SWITCH_BUILD/clannad-remake.nro"
echo "built $SWITCH_BUILD/clannad-remake.nro ($(wc -l < "$SWITCH_BUILD/assets.txt") asset slots, $(wc -l < "$SWITCH_BUILD/files.txt") text/ files)"
