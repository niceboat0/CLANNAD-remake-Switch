#!/usr/bin/env bash
# Makes an installable CLANNAD NSP with YOUR OWN console keys. Linux or WSL.
#
#   ./make-nsp.sh /path/to/prod.keys
#       Slim NSP (default): CLANNAD.nsp holds only the program (no RomFS, well under 100 MB).
#       The game data stays on the SD card in sdmc:/switch/clannad-remake/data/ (make one with
#       ./make-data.sh). Updating the game = reinstall only this small NSP; the data stays.
#
#   ./make-nsp.sh --full /path/to/prod.keys [ASSETS_ROOT]
#       Full NSP: CLANNAD-full.nsp with all game data in its RomFS (about 5 GB; git, Python 3,
#       ~15 GB free). Without ASSETS_ROOT the needed asset files are fetched like make-data.sh.
#
#   ./make-nsp.sh --diag /path/to/prod.keys [--signed-npdm FILE]
#       "Unable to start software" diagnostics: small labelled NSPs in diag-nsp/, each with its own
#       title ID so they can all be installed at once (see switch/README.md, "NSP 无法启动"):
#         T  canary program, libnx npdm, no-save NACP, logo   does ANY self-made NSP start?
#         U  canary program, our npdm + our NACP              our metadata, trivial program
#         A  game + generated logo                            B  game + libnx template npdm
#         C  game + no-save NACP                              D  game + logo + libnx npdm + no-save
#         S  (only with --signed-npdm) canary + a Nintendo-signed main.npdm from YOUR OWN game
#            dump, packed under that game's title ID: starts only if the ACID check is the blocker
#
# Options for a single NSP (combine freely; Python 3 is needed for --tid/--no-save/--signed-npdm):
#   --logo[=DIR]      logo section (default: the kit's generated logo), or your own DIR holding
#                     NintendoLogo.png (160x40 RGBA) + StartupMovie.gif (256x80), e.g. extracted
#                     from your own game. If you unzipped a logo zip, pass its inner logo/ folder:
#                     --logo=./logo (not the zip's top folder). Your files are validated as-is:
#                     off-spec files are an error, never stretched/resized by ffmpeg. Nintendo's
#                     own logo files are not in the kit and must not be redistributed.
#   --no-logo         no logo section (logo is on by default; V3 showed it is not required)
#   --tid HEX         another title ID (xx...000, first byte 01-ff); patches npdm (ACI0 + ACID range)
#                     and NACP. renpy2nsp-style IDs (first byte 10-ff, e.g. 114C414E4E000000) work too
#   --npdm-template   libnx/hacBrewPack template npdm instead of switch/npdm.json
#   --no-save         NACP without account save data / user selection (saves go to the SD card)
#   --video-capture N NACP video capture: 0 Disable (default), 1 Manual, 2 Enable (crashed am in V2?)
#   --no-user-select  NACP: no user selection at launch (keeps account save sizes)
#   --no-account-save NACP: no account save data (keeps user selection)
#   --canary          pack the canary program instead of the game
#   --signed-npdm F   use F (a Nintendo-signed main.npdm) untouched, its own title ID, and
#                     hacBrewPack --nosignncasig2. Installs OVER that game if it is installed.
#   --out NAME        output file name
#
#   prod.keys    dumped from your own Switch with Lockpick_RCM. Never share it.
# Environment: HACBREWPACK=path (default ./hacbrewpack or hacbrewpack on PATH), WORK=dir.
set -euo pipefail
KIT=$(cd "$(dirname "$0")" && pwd)
NACP_OPTS=()
FULL= DIAG= LOGO=$KIT/diag/logo LOGO_USER= TID_ARG= NPDM_TEMPLATE= NO_SAVE= CANARY= SIGNED= OUTNAME=
ARGS=()
while [ $# -gt 0 ]; do
    case "$1" in
        --full) FULL=1 ;;
        --slim) FULL= ;;
        --diag) DIAG=1 ;;
        --logo) LOGO=$KIT/diag/logo; LOGO_USER= ;;
        --no-logo) LOGO=; LOGO_USER= ;;
        --logo=*)
            logo_arg=${1#--logo=}
            [ -n "$logo_arg" ] && [ -d "$logo_arg" ] ||
                { echo "error: --logo=DIR: '$logo_arg' is not a directory; pass the folder holding NintendoLogo.png + StartupMovie.gif (e.g. --logo=./logo, the logo/ folder inside an unzipped logo zip)" >&2; exit 1; }
            LOGO=$(cd "$logo_arg" && pwd); LOGO_USER=1 ;;
        --tid) TID_ARG=${2:?--tid needs a value}; shift ;;
        --tid=*) TID_ARG=${1#--tid=} ;;
        --npdm-template) NPDM_TEMPLATE=1 ;;
        --no-save) NO_SAVE=1 ;;
        --video-capture) NACP_OPTS+=(--video-capture "${2:?--video-capture needs 0, 1 or 2}"); shift ;;
        --no-user-select) NACP_OPTS+=(--no-user-select) ;;
        --no-account-save) NACP_OPTS+=(--no-account-save) ;;
        --canary) CANARY=1 ;;
        --signed-npdm) SIGNED=$(realpath "${2:?--signed-npdm needs a file}"); shift ;;
        --signed-npdm=*) SIGNED=$(realpath "${1#--signed-npdm=}") ;;
        --out) OUTNAME=${2:?--out needs a name}; shift ;;
        -h|--help) sed -n '2,44p' "$0"; exit 0 ;;
        -*) echo "error: unknown option $1 (see --help)" >&2; exit 1 ;;
        *) ARGS+=("$1") ;;
    esac
    shift
done
KEYS=${ARGS[0]:-}
[ -n "$KEYS" ] || { echo "usage: ./make-nsp.sh [--full|--diag] [options] /path/to/prod.keys [ASSETS_ROOT]" >&2; exit 1; }
[ -f "$KEYS" ] || { echo "error: $KEYS not found" >&2; exit 1; }
KEYS=$(cd "$(dirname "$KEYS")" && pwd)/$(basename "$KEYS")
ROOT=${ARGS[1]:-}
WORK=${WORK:-$KIT/work}
export WORK
BASE_TID=$(tr -d ' \n\r' < "$KIT/TITLE_ID")
VERSION=$(cat "$KIT/VERSION" 2>/dev/null || echo 0.0.0)
HBP=${HACBREWPACK:-}
if [ -z "$HBP" ]; then
    if [ -x "$KIT/hacbrewpack" ]; then HBP=$KIT/hacbrewpack; else HBP=$(command -v hacbrewpack || true); fi
fi
[ -n "$HBP" ] || { echo "error: hacbrewpack not found (set HACBREWPACK=...)" >&2; exit 1; }
mkdir -p "$WORK"
need_python() { command -v python3 >/dev/null || { echo "error: python3 is needed for $1" >&2; exit 1; }; }

# The logo section wants exactly NintendoLogo.png 160x40 RGBA + StartupMovie.gif
# 256x80; off-spec files can stop the title launching. Echoes the directory to
# pack. A user-supplied --logo=DIR is validated as-is and packed untouched:
# off-spec files are an error, never stretched to size by ffmpeg (that would
# distort the logo). Only the kit's own generated logo may be converted into
# $WORK as a fallback, since the kit controls those pixels.
normalize_logo() {
    local dir=$1 user=${2:-}
    if [ ! -f "$dir/NintendoLogo.png" ] || [ ! -f "$dir/StartupMovie.gif" ]; then
        if [ -f "$dir/logo/NintendoLogo.png" ] && [ -f "$dir/logo/StartupMovie.gif" ]; then
            echo "error: $dir holds a logo/ subfolder; pass that folder instead: --logo=$dir/logo" >&2
        else
            echo "error: $dir needs NintendoLogo.png and StartupMovie.gif directly inside it (e.g. --logo=./logo, the logo/ folder from an unzipped logo zip)" >&2
        fi
        exit 1
    fi
    if [ ! -f "$KIT/scripts/check_icon.py" ] || ! command -v python3 >/dev/null; then
        [ -z "$user" ] || { echo "error: cannot validate --logo=$dir (python3 + scripts/check_icon.py needed); refusing to pack an unvalidated logo" >&2; exit 1; }
        echo "$dir"; return
    fi
    if python3 "$KIT/scripts/check_icon.py" logo "$dir" >/dev/null 2>&1; then
        echo "$dir"; return
    fi
    python3 "$KIT/scripts/check_icon.py" logo "$dir" >&2 || true
    [ -z "$user" ] ||
        { echo "error: --logo=$dir is off-spec (want NintendoLogo.png 160x40 RGBA, StartupMovie.gif 256x80); fix the files yourself -- they will not be stretched/resized for you. Or drop --logo= to use the kit's generated logo, or pass --no-logo" >&2; exit 1; }
    command -v ffmpeg >/dev/null ||
        { echo "error: logo files are off-spec (NintendoLogo.png 160x40 RGBA, StartupMovie.gif 256x80) and ffmpeg is not available to convert them" >&2; exit 1; }
    local out=$WORK/logo-normalized
    rm -rf "$out" && mkdir -p "$out"
    echo "==> converting logo files to spec (160x40 RGBA PNG, 256x80 GIF)" >&2
    ffmpeg -loglevel error -y -i "$dir/NintendoLogo.png" -map_metadata -1 \
        -vf "scale=160:40,format=rgba" -frames:v 1 "$out/NintendoLogo.png"
    ffmpeg -loglevel error -y -i "$dir/StartupMovie.gif" -map_metadata -1 \
        -vf "scale=256:80" -loop 0 "$out/StartupMovie.gif"
    python3 "$KIT/scripts/check_icon.py" logo "$out" >&2
    echo "$out"
}

# pack NAME OUTFILE PROGRAM NPDM TID NACP_MODE LOGO_DIR SUFFIX SIGNED ROMFS_DIR
#   PROGRAM   exefs/main to use; NPDM the npdm to start from; TID the title ID (hex)
#   NACP_MODE kit (control.nacp as built) | full | minimal; SUFFIX appended to the title names
#   SIGNED    1 = keep the npdm byte for byte and skip hacBrewPack's ACID key patch
# Everything is staged in $WORK/stage: hacBrewPack edits main.npdm and control.nacp in place
# (ACI0 title ID, ACID public key, NACP logo handling), so the kit's own files stay untouched.
pack() {
    local name=$1 outfile=$2 program=$3 npdm=$4 tid=$5 nacp_mode=$6 logo=$7 suffix=$8 signed=$9
    local romfs=${10:-}
    local stage=$WORK/stage
    rm -rf "$stage" && mkdir -p "$stage/exefs" "$stage/control"
    cp "$program" "$stage/exefs/main"
    if [ -n "$signed" ] || [ "$tid" = "$BASE_TID" ]; then
        cp "$npdm" "$stage/exefs/main.npdm"
    else
        python3 "$KIT/scripts/patch_npdm.py" --tid "$tid" "$npdm" "$stage/exefs/main.npdm" >/dev/null
    fi
    cp "$KIT"/control/icon_*.dat "$stage/control/"
    case "$nacp_mode" in
        kit) cp "$KIT/control/control.nacp" "$stage/control/control.nacp" ;;
        full) python3 "$KIT/scripts/make_nacp.py" --title-id "$tid" --version "$VERSION" \
                  --title-suffix "$suffix" ${NACP_OPTS[@]+"${NACP_OPTS[@]}"} \
                  --out "$stage/control/control.nacp" >/dev/null ;;
        minimal) python3 "$KIT/scripts/make_nacp.py" --title-id "$tid" --version "$VERSION" \
                  --title-suffix "$suffix" --minimal --out "$stage/control/control.nacp" >/dev/null ;;
    esac
    local opts=()
    if [ -n "$romfs" ]; then opts+=(--romfsdir "$romfs"); else opts+=(--noromfs); fi
    if [ -n "$logo" ]; then
        [ -f "$logo/NintendoLogo.png" ] && [ -f "$logo/StartupMovie.gif" ] ||
            { echo "error: $logo needs NintendoLogo.png and StartupMovie.gif" >&2; exit 1; }
        opts+=(--logodir "$logo")
    else
        opts+=(--nologo)
    fi
    if [ -n "$signed" ]; then opts+=(--nosignncasig2); fi
    echo "==> packing $name: $(basename "$outfile")  title $tid"
    (
        cd "$WORK"
        rm -rf nca tmp out bak
        "$HBP" -k "$KEYS" --titleid "$(echo "$tid" | tr 'A-F' 'a-f')" \
            --exefsdir "$stage/exefs" --controldir "$stage/control" "${opts[@]}" \
            --nspdir out --tempdir tmp --ncadir nca --backupdir bak > "$WORK/hacbrewpack-$name.log" 2>&1 ||
            { cat "$WORK/hacbrewpack-$name.log" >&2; echo "error: hacbrewpack failed ($name)" >&2; exit 1; }
        mv "$(ls out/*.nsp | head -n1)" "$outfile"
        rm -rf nca tmp bak out
    )
    rm -rf "$stage"
}

if [ -n "$LOGO" ]; then LOGO=$(normalize_logo "$LOGO" "$LOGO_USER"); fi

if [ -n "$DIAG" ]; then
    need_python --diag
    STID=
    if [ -n "$SIGNED" ]; then
        STID=$(python3 "$KIT/scripts/patch_npdm.py" --print-tid "$SIGNED" --require-signed)
    fi
    D=$KIT/diag-nsp
    rm -rf "$D" && mkdir -p "$D"
    GAME=$KIT/exefs/main OURS=$KIT/exefs/main.npdm TPL=$KIT/diag/libnx-template.npdm
    CAN=$KIT/diag/canary L=$KIT/diag/logo
    #    name  file                         program npdm  title ID          NACP    logo suffix
    pack T "$D/T-canary-environment.nsp"    "$CAN"  "$TPL" 05004C414E540000 minimal "$L" " [T]" ""
    pack U "$D/U-canary-our-metadata.nsp"   "$CAN"  "$OURS" 05004C414E550000 full   ""   " [U]" ""
    pack A "$D/A-game-logo.nsp"             "$GAME" "$OURS" 05004C414E410000 full   "$L" " [A]" ""
    pack B "$D/B-game-libnx-npdm.nsp"       "$GAME" "$TPL" 05004C414E420000 full    ""   " [B]" ""
    pack C "$D/C-game-no-save.nsp"          "$GAME" "$OURS" 05004C414E430000 minimal ""  " [C]" ""
    pack D "$D/D-game-all-combined.nsp"     "$GAME" "$TPL" 05004C414E440000 minimal "$L" " [D]" ""
    if [ -n "$SIGNED" ]; then
        echo "    S uses title $STID (the game that npdm came from): installing S replaces that game's program."
        pack S "$D/S-canary-signed-npdm-$STID.nsp" "$CAN" "$SIGNED" "$STID" minimal "$L" " [S]" 1
    fi
    cat > "$D/README.txt" <<EOF
CLANNAD NSP 启动诊断（每个 NSP 标题 ID 不同，可同时安装；HOME 菜单里名字后面有 [T] [U] [A] 等）
T 05004C414E540000  最小测试程序 + libnx 模板 npdm + 无存档 NACP + logo   → 任何自制 NSP 能否启动
U 05004C414E550000  最小测试程序 + 我们的 npdm + 我们的 NACP（存档/选用户）→ 我们的元数据
A 05004C414E410000  游戏 + logo
B 05004C414E420000  游戏 + libnx 模板 npdm
C 05004C414E430000  游戏 + 无存档 NACP
D 05004C414E440000  游戏 + logo + libnx 模板 npdm + 无存档 NACP
S （仅在给了 --signed-npdm 时）最小测试程序 + 任天堂签名的 npdm，用那款游戏的标题 ID
建议顺序：T → U → D → A/B/C。结果的含义见 switch/README.md 的“NSP 无法启动”。
测试程序启动后会写 sdmc:/switch/clannad-remake/nsp-canary-<标题ID>.txt。
测完请在“数据管理”里删除这些诊断软件。
EOF
    ls -la "$D"
    echo "==> $D: install T first. See README.txt there and switch/README.md (\"NSP 无法启动\")."
    exit 0
fi

# Single NSP.
PROGRAM=$KIT/exefs/main
NPDM=$KIT/exefs/main.npdm
TID=$BASE_TID
NACP_MODE=kit
SIGNED_FLAG=
[ -n "$CANARY" ] && PROGRAM=$KIT/diag/canary
[ -n "$NPDM_TEMPLATE" ] && NPDM=$KIT/diag/libnx-template.npdm
if [ -n "$TID_ARG" ]; then
    need_python --tid
    TID=$(echo "$TID_ARG" | tr 'a-f' 'A-F' | sed 's/^0X//')
    [[ $TID =~ ^(0[1-9A-F]|[1-9A-F][0-9A-F])[0-9A-F]{11}000$ ]] || { echo "error: --tid must be 16 hex digits, first byte 01-ff, ending in 000" >&2; exit 1; }
    NACP_MODE=full
fi
if [ -n "$SIGNED" ]; then
    need_python --signed-npdm
    NPDM=$SIGNED
    SIGNED_FLAG=1
    TID=$(python3 "$KIT/scripts/patch_npdm.py" --print-tid "$SIGNED" --require-signed)
    [ -z "$TID_ARG" ] || [ "$TID_ARG" = "$TID" ] || echo "warning: --tid ignored; a signed npdm keeps its own title ID $TID" >&2
    NACP_MODE=full
    echo "warning: title $TID belongs to the game this npdm came from; installing replaces that game's program." >&2
fi
if [ ${#NACP_OPTS[@]} -gt 0 ]; then need_python --video-capture/--no-user-select/--no-account-save; NACP_MODE=full; fi
if [ -n "$NO_SAVE" ]; then need_python --no-save; NACP_MODE=minimal; fi

ROMFS=
if [ -n "$FULL" ]; then
    ASSETS=()
    if [ -n "$ROOT" ]; then ASSETS=(--assets "$ROOT"); fi
    "$KIT/make-data.sh" --out "$WORK/romfs" ${ASSETS[@]+"${ASSETS[@]}"}
    ROMFS=$WORK/romfs
    NAME=CLANNAD-full.nsp
else
    # hacBrewPack's --noromfs: the program NCA gets no RomFS section (main.c / nca.c).
    NAME=CLANNAD.nsp
fi
[ -n "$CANARY" ] && NAME=CLANNAD-canary.nsp
[ -n "$OUTNAME" ] && NAME=$OUTNAME
pack main "$KIT/$NAME" "$PROGRAM" "$NPDM" "$TID" "$NACP_MODE" "$LOGO" "" "$SIGNED_FLAG" "$ROMFS"
echo "==> $KIT/$NAME ($(du -h "$KIT/$NAME" | cut -f1))"
if [ -n "$FULL" ]; then
    echo "    Remake data is built in. Keep player-owned resources in sdmc:/switch/clannad-remake/original/."
elif [ -z "$CANARY" ]; then
    echo "    Needs the game data in sdmc:/switch/clannad-remake/data/ (./make-data.sh)."
fi
echo "    Install it with DBI (or another installer) on your own console only."
