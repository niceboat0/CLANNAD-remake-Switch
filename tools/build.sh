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
    cargo "$@"
    # Switch builds are cross-compiled and never run tests: exercise the shared input/UI paths
    # the Switch port relies on here (controller mapping, menus, archive, settings, prompts).
    # ui::gamepad is horizon-only and cannot run on a desktop host.
    cargo test --locked --lib -- --test-threads=1 gamepad:: switch_saves::
    exec cargo test --locked --bin clannad-remake -- --test-threads=1 \
        ui::menu:: ui::archive:: ui::reading:: ui::confirm:: \
        ui::settings_input:: ui::switch_guide:: ui::title:: decoded_music_keeps_two_tracks
fi
exec cargo "$@"
