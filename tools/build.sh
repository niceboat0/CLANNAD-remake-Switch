#!/usr/bin/env bash
set -euo pipefail
project_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$project_root"
if [[ "$(uname -s)" == "Linux" ]]; then
    python3 tools/prepare_linux.py
    if [[ "$(uname -m)" == "x86_64" ]]; then
        export RUSTC_WORKSPACE_WRAPPER="$project_root/tools/rustc-workspace.sh"
    fi
    export PKG_CONFIG_PATH="$project_root/.build-deps/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
fi
if [[ "${GITHUB_ACTIONS:-}" == true && "${1:-}" == test ]]; then
    python3 switch/scripts/check-patches.py
    python3 -m unittest discover -s .github/ci -p test_switch_patches.py
fi
exec cargo "$@"
