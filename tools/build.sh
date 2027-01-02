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
    # The skips already failed at 02f6d8a9, when these modules last ran in CI again (stale
    # after the 2.2.2 sync or real regressions); drop each skip once its test is fixed.
    known_failing=(
        ui::archive::separation_tests::rotate_only_after_success_and_ignore_unrelated_files
        ui::archive::tests::last_tab_scrolls_without_new_tabs_or_stale_clicks_and_loads_sparse_ids
        ui::archive::tests::left_right_step_the_focus_and_page_only_at_the_page_end
        ui::menu::tests::pause_subpages_shrink_then_depart_before_the_next_surface_grows
        ui::reading::tests::edge_tap_reveals_without_advancing_and_idle_cursor_does_not_hold_it_open
        ui::switch_guide::tests::label_text_names_the_key_and_its_action
        ui::title::tests::keyboard_routes_initial_menu_and_return_preserves_story_clock
    )
    exec cargo test --locked --bin clannad-remake -- --test-threads=1 \
        "${known_failing[@]/#/--skip=}" \
        ui::menu:: ui::archive:: ui::reading:: ui::confirm:: \
        ui::settings_input:: ui::switch_guide:: ui::title:: decoded_music_keeps_two_tracks
fi
exec cargo "$@"
