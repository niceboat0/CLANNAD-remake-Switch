#!/usr/bin/env bash
# Downloads the exact crates.io versions in Cargo.lock that need Horizon support and applies
# switch/patches/<crate>.patch to each, into switch/build/crates/<crate>. The patches come from
# MakrSas/horizon-switch (libc, getrandom, winit's platform_impl/nx, wgpu/wgpu-core/wgpu-hal
# GLES on switch-mesa EGL; MIT, crates themselves MIT/Apache-2.0), the android_platform branch
# (glyphon's GLES shader fix) and this port (memmap2 stub on Horizon).
set -euo pipefail
. "$(dirname "$0")/env.sh"
ROOT=$(cd "$SWITCH_DIR/.." && pwd)
python3 "$SWITCH_DIR/scripts/check-patches.py"
DEST=$SWITCH_BUILD/crates
STAMP=$DEST/.prepared
WANT=$(cat "$SWITCH_DIR"/patches/*.patch "$0" | sha256sum | cut -c1-16)
if [ -f "$STAMP" ] && [ "$(cat "$STAMP")" = "$WANT" ]; then
    exit 0
fi
rm -rf "$DEST"
mkdir -p "$DEST"
# name version checksum, read from Cargo.lock so the patched copy is the locked one.
locked() {
    python3 - "$ROOT/Cargo.lock" "$1" "$2" <<'PY'
import re, sys
lock, name, prefix = sys.argv[1:]
for block in open(lock).read().split("[[package]]"):
    n = re.search(r'^name = "([^"]+)"', block, re.M)
    v = re.search(r'^version = "([^"]+)"', block, re.M)
    c = re.search(r'^checksum = "([^"]+)"', block, re.M)
    if n and v and c and n.group(1) == name and v.group(1).startswith(prefix):
        print(v.group(1), c.group(1))
        break
else:
    sys.exit(f"{name} {prefix} is not in Cargo.lock")
PY
}
fetch() { # crate version-prefix [dir-name] [patch-name]
    local name=$1 prefix=$2 dir=${3:-$1} patch=${4:-$1} version sum archive
    read -r version sum < <(locked "$name" "$prefix")
    archive=$DEST/$name-$version.crate
    curl -sSfL --retry 3 "https://static.crates.io/crates/$name/$name-$version.crate" -o "$archive"
    echo "$sum  $archive" | sha256sum -c --quiet -
    tar xzf "$archive" -C "$DEST"
    rm "$archive"
    mv "$DEST/$name-$version" "$DEST/$dir"
    (cd "$DEST/$dir" && GIT_CEILING_DIRECTORIES="$DEST" git apply -p1 "$SWITCH_DIR/patches/$patch.patch")
    echo "patched $name $version"
}
fetch libc 0.2.
fetch getrandom 0.3.
fetch getrandom 0.4. getrandom-04 getrandom-0.4
fetch memmap2 0.9.
fetch winit 0.30.
fetch wgpu 30.
fetch wgpu-core 30.
fetch wgpu-core-deps-windows-linux-android 30.
fetch wgpu-hal 30.
fetch glyphon 0.12.
echo "$WANT" > "$STAMP"
