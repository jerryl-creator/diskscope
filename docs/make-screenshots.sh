#!/bin/sh
# Regenerates the README images in docs/images from a demo folder and a
# demo disk image, so no real paths, names or serial numbers appear.
#
#   sh docs/make-screenshots.sh            # everything
#   sh docs/make-screenshots.sh app        # the DiskSight app (Tauri) only
#   sh docs/make-screenshots.sh gui        # DiskSight Classic (egui) only
#   sh docs/make-screenshots.sh tui        # TUI animation only
#   sh docs/make-screenshots.sh compose    # theme strip + social preview
#
# Needs: KDE Plasma (spectacle) for the GUI shots, rsvg-convert, ImageMagick
# (magick), ffmpeg, sfdisk, mkfs.fat, mkfs.ext4. The GUI windows open on
# your screen for a few seconds each: don't click elsewhere meanwhile.
set -eu
cd "$(dirname "$0")/.."
ROOT=$(pwd)
OUT=$ROOT/docs/images
DEMO=/tmp/demo
DISK=/tmp/demo-disk.img
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
# Inputs for the composites only; not committed.
SRC=$ROOT/target/screenshots
mkdir -p "$OUT" "$SRC"

# ------------------------------------------------------------- demo data

# fallocate gives files real blocks (the scan counts on-disk size) without
# writing them. /tmp is usually RAM: the whole demo is about 1 GiB.
f() { mkdir -p "$(dirname "$DEMO/$1")"; fallocate -l "$2" "$DEMO/$1"; }

demo_data() {
    rm -rf "$DEMO"
    f "Videos/Holiday 2025.mp4" 160M
    f "Videos/Concert.mkv" 110M
    for i in 1 2 3 4 5 6; do f "Videos/Clips/clip-0$i.mp4" "$((8 + i * 3))M"; done
    for i in $(seq 10 39); do f "Photos/2024/IMG_20$i.jpg" "$((2 + i % 4))M"; done
    for i in $(seq 40 61); do f "Photos/2025/IMG_20$i.jpg" "$((3 + i % 3))M"; done
    for i in 1 2 3 4 5; do f "Photos/RAW/DSC0$i.cr3" 24M; done
    f "Games/Starfall/data.pak" 140M
    f "Games/Starfall/textures.pak" 70M
    f "Games/Starfall/game.exe" 12M
    for i in 1 2 3 4 5 6 7 8 9; do f "Music/Northern Lights/0$i - Track.flac" "$((18 + i))M"; done
    for i in 1 2 3 4 5 6; do f "Music/Live Sessions/0$i - Live.flac" 21M; done
    mkdir -p "$DEMO/Projects/website/src" "$DEMO/Projects/engine/src"
    echo '{"name":"website"}' > "$DEMO/Projects/website/package.json"
    for i in $(seq 1 120); do f "Projects/website/node_modules/pkg-$i/index.js" "$((40 + i))K"; done
    f "Projects/website/node_modules/esbuild/bin/esbuild" 9M
    printf '[package]\nname = "engine"\n' > "$DEMO/Projects/engine/Cargo.toml"
    f "Projects/engine/target/release/engine" 38M
    f "Projects/engine/target/release/deps/libengine.rlib" 26M
    for i in 1 2 3 4 5; do f "Projects/engine/src/mod$i.rs" 24K; done
    f "Downloads/ubuntu-24.04-desktop.iso" 95M
    f "Downloads/setup-tool.exe" 48M
    f "Downloads/photos-backup.zip" 36M
    f "Downloads/manual.pdf" 4M
    touch -d '90 days ago' "$DEMO/Downloads/ubuntu-24.04-desktop.iso" "$DEMO/Downloads/setup-tool.exe" "$DEMO/Downloads/photos-backup.zip"
    for n in "Budget 2026.xlsx:600K" "Thesis.pdf:9M" "Notes.md:12K" "Contract.docx:300K" "Scans/passport-copy.pdf:2M"; do
        f "Documents/${n%%:*}" "${n##*:}"
    done
    f ".cache/thumbnails/large.db" 22M
    f ".cache/browser/Cache_Data" 30M
    echo "demo folder: $(du -sh "$DEMO" | cut -f1) in $DEMO"
}

# A 2 GiB disk image with EFI, Linux and Windows partitions and free space.
demo_disk() {
    rm -f "$DISK"
    truncate -s 2G "$DISK"
    sfdisk -q "$DISK" <<'EOF'
label: gpt
start=2048, size=300MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI system"
size=1000MiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="Linux root"
size=420MiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Windows data"
EOF
    mkfs.fat -F 32 -n EFI --offset=2048 "$DISK" 307200 >/dev/null 2>&1
    mkfs.ext4 -q -F -L root -E offset=$((616448 * 512)) "$DISK" 1000M
    echo "demo disk: $DISK"
}

# ------------------------------------------------------------- GUI shots

# Runs the GUI with a fresh config ($1 = settings lines) and saves the
# window, without title bar or shadow, as $OUT/$2.png. Extra args follow.
# Pages that show your own folders (Tests) are left out on purpose.
shot() {
    settings=$1 name=$2
    shift 2
    cfg=$WORK/cfg-$name
    mkdir -p "$cfg/disksight"
    printf '%b' "$settings" > "$cfg/disksight/settings"
    # DATA: a data folder (health history) other than your own.
    DISKSIGHT_SCREENSHOT=1 DISKSIGHT_WINDOW=${WINDOW:-1120x720} XDG_CONFIG_HOME=$cfg XDG_DATA_HOME=${DATA:-$WORK/data-empty} ./target/release/disksight-gui "$@" >/dev/null 2>&1 &
    pid=$!
    sleep "${WAIT:-4}"
    spectacle -b -n -a -e -S -o "$WORK/$name.png" 2>/dev/null
    sleep 1
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    # 1600 px wide is sharp on high-DPI screens and still small.
    magick "$WORK/$name.png" -resize '1600x>' -strip "${DEST:-$OUT}/$name.png"
    echo "  $name.png"
}

DARK='theme=Aurora\nfollow_system=off\nsidebar=full\n'

CARD=/tmp/demo-card.img

# A camera card (FAT32) with photos, three of them and a PDF deleted.
demo_card() {
    d=$WORK/card
    mkdir -p "$d"
    # Long names: FAT keeps them in long-name entries, so they come back whole.
    magick -size 1600x1067 plasma:fractal -blur 0x2 -quality 90 "$d/Beach sunset.jpg"
    magick -size 1600x1067 plasma:orange-purple -quality 90 "$d/Birthday party.jpg"
    magick -size 1600x1067 gradient:skyblue-seagreen -swirl 160 -quality 90 "$d/Mountain lake.jpg"
    magick -size 1600x1067 plasma:green-yellow -quality 90 "$d/Old town square.jpg"
    magick -size 600x800 xc:white -pointsize 28 -annotate +50+100 'Trip plan' "$d/Trip plan.pdf"
    rm -f "$CARD"
    truncate -s 256M "$CARD"
    mkfs.fat -F 32 -n CAMERA "$CARD" >/dev/null
    mmd -i "$CARD" ::/DCIM
    for f in "$d"/*; do mcopy -i "$CARD" "$f" "::/DCIM/$(basename "$f")"; done
    mdel -i "$CARD" "::/DCIM/Beach sunset.jpg" "::/DCIM/Mountain lake.jpg" "::/DCIM/Old town square.jpg" "::/DCIM/Trip plan.pdf"
    echo "demo card: $CARD"
}

# Sixty days of readings for every disk (SATA and NVMe), media errors rising.
demo_history() {
    mkdir -p "$WORK/data/disksight/history"
    lsblk -dno MODEL,SERIAL -I 8,259 2>/dev/null | while read -r line; do
        file=$(echo "$line" | sed 's/  */ /g; s/[^A-Za-z0-9.-]/_/g; s/^_*//; s/_*$//')
        python3 - "$WORK/data/disksight/history/$file.log" <<'PY'
import sys, math, time
now = int(time.time()); out = []
for i in range(40):
    t = now - int((39 - i) * 1.5 * 86400)
    media = 0 if i < 30 else (3 if i < 36 else 12 + (i - 36) * 3)
    out.append(f"t={t}\tstatus={'Good' if i < 37 else 'Warning'}\ttemp={40 + int(6 * math.sin(i / 3)) + i % 4}\thours={4400 + i * 5}\tlife=2\twritten={(9000 + i * 40) * 10**9}\tspare={100 if i < 34 else 97}\tc:Media errors={media}\tc:Error log entries={4 + i // 8}\tc:Unsafe shutdowns={40 + i // 5}")
open(sys.argv[1], 'w').write("\n".join(out) + "\n")
PY
    done
}

gui() {
    [ -d "$DEMO" ] || demo_data
    [ -f "$DISK" ] || demo_disk
    cargo build --release -q -p disksight-gui
    echo "GUI screenshots:"
    shot "${DARK}usage_mode=treemap\n" usage "$DEMO" --tab usage
    shot "${DARK}usage_mode=files\n" files "$DEMO" --tab usage
    shot "$DARK" partitions --tab partitions --image "$DISK"
    shot "$DARK" assistant --tab assistant
    shot "$DARK" appearance --tab appearance
    [ -f "$CARD" ] || demo_card
    WAIT=7 WINDOW=1120x1180 shot "$DARK" recover --recover-image "$CARD"
    demo_history
    DATA=$WORK/data shot "${DARK}zoom=0.80\n" history --tab history
    for t in paper ocean ember high-contrast; do
        n=$(echo "$t" | tr -d -)
        DEST=$SRC shot "theme=$t\nfollow_system=off\nsidebar=full\nusage_mode=treemap\n" "theme-$n" "$DEMO" --tab usage
    done
    cp "$OUT/usage.png" "$SRC/theme-aurora.png"
}

# ------------------------------------------------------------- app shots

# The DiskSight app (crates/app), debug build: its demo switches
# (DISKSIGHT_DEMO) and the simulated drive only exist there. The drive
# list shows just the demo disk image (DISKSIGHT_FAKE_ONLY), so no model
# name or serial number of this machine appears. The README images are the
# app's; DiskSight Classic shots go to target/screenshots/classic.
ashot() {
    settings=$1 name=$2
    shift 2
    cfg=$WORK/acfg-$name
    mkdir -p "$cfg/disksight"
    printf '%b' "$settings" > "$cfg/disksight/settings"
    DISKSIGHT_FAKE_DISK=$DISK DISKSIGHT_FAKE_ONLY=1 DISKSIGHT_FAKE_NAME='Demo drive' \
        XDG_CONFIG_HOME=$cfg XDG_DATA_HOME=${DATA:-$WORK/data-empty} ./target/debug/disksight-app "$@" >/dev/null 2>&1 &
    pid=$!
    sleep "${WAIT:-6}"
    spectacle -b -n -a -e -S -o "$WORK/$name.png" 2>/dev/null
    sleep 1
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    # Only keep a capture of the app's own window (1280 x 800 at scale 1,
    # or a multiple); anything else means another window was in front.
    w=$(magick identify -format '%w' "$WORK/$name.png" 2>/dev/null || echo 0)
    h=$(magick identify -format '%h' "$WORK/$name.png" 2>/dev/null || echo 0)
    if [ $((w * 800)) -ne $((h * 1280)) ] || [ "$w" -lt 1280 ]; then
        echo "  $name.png: another window was captured (${w}x$h), skipped" >&2
        rm -f "$WORK/$name.png"
        return 0
    fi
    magick "$WORK/$name.png" -resize '1600x>' -strip "${DEST:-$OUT}/$name.png"
    echo "  $name.png"
}

ADARK='theme=aurora\n'

app() {
    [ -d "$DEMO" ] || demo_data
    [ -f "$DISK" ] || demo_disk
    [ -f "$CARD" ] || demo_card
    (cd crates/app/ui && npm run build >/dev/null)
    cargo build -q -p disksight-app
    echo "App screenshots:"
    ashot "$ADARK" usage "$DEMO"
    DISKSIGHT_DEMO=files ashot "$ADARK" files "$DEMO"
    # A copy, so the shown path is short; edits are only queued anyway.
    cp "$DISK" /tmp/demo-parts.img
    DISKSIGHT_DEMO=parts-edit ashot "$ADARK" partitions /tmp/demo-parts.img
    DISKSIGHT_DEMO=assistant ashot "$ADARK" assistant
    DISKSIGHT_DEMO=settings ashot "$ADARK" appearance
    WAIT=10 DISKSIGHT_DEMO=recgrid ashot "$ADARK" recover "$CARD"
    demo_history_for 'Demo drive test0'
    DATA=$WORK/data DISKSIGHT_DEMO=history ashot "$ADARK" history
    for t in paper ocean ember high-contrast; do
        n=$(echo "$t" | tr -d -)
        DEST=$SRC ashot "theme=$t\n" "theme-$n" "$DEMO"
    done
    cp "$OUT/usage.png" "$SRC/theme-aurora.png"
}

# Health history for the history file id $1 (model, then serial or, without
# one, the device name), like demo_history.
demo_history_for() {
    mkdir -p "$WORK/data/disksight/history"
    file=$(echo "$1" | sed 's/  */ /g; s/[^A-Za-z0-9.-]/_/g; s/^_*//; s/_*$//')
    python3 - "$WORK/data/disksight/history/$file.log" <<'PY'
import sys, math, time
now = int(time.time()); out = []
for i in range(40):
    t = now - int((39 - i) * 1.5 * 86400)
    media = 0 if i < 30 else (3 if i < 36 else 12 + (i - 36) * 3)
    out.append(f"t={t}\tstatus={'Good' if i < 37 else 'Warning'}\ttemp={40 + int(6 * math.sin(i / 3)) + i % 4}\thours={4400 + i * 5}\tlife=2\twritten={(9000 + i * 40) * 10**9}\tspare={100 if i < 34 else 97}\tc:Media errors={media}\tc:Error log entries={4 + i // 8}\tc:Unsafe shutdowns={40 + i // 5}")
open(sys.argv[1], 'w').write("\n".join(out) + "\n")
PY
}

# ------------------------------------------------------------- TUI animation

tui() {
    [ -d "$DEMO" ] || demo_data
    echo "TUI frames:"
    DISKSIGHT_DEMO_DIR=$DEMO DISKSIGHT_FRAMES=$WORK/frames \
        cargo test -q -p disksight --release -- --ignored demo_frames >/dev/null
    : > "$WORK/list.txt"
    for svg in "$WORK"/frames/*.svg; do
        png=${svg%.svg}.png
        rsvg-convert -z 2 "$svg" -o "$png"
        # File names end in the frame's duration in tenths of a second.
        d=${svg##*-}; d=${d%.svg}
        printf "file '%s'\nduration %s\n" "$png" "$(awk "BEGIN{print $d/10}")" >> "$WORK/list.txt"
    done
    # The concat demuxer needs the last file repeated to honour its duration.
    tail -2 "$WORK/list.txt" | head -1 >> "$WORK/list.txt"
    ffmpeg -loglevel error -y -f concat -safe 0 -i "$WORK/list.txt" \
        -vf "scale=1100:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=64[p];[b][p]paletteuse=dither=none" \
        "$OUT/tui.gif"
    cp "$(ls "$WORK"/frames/*.png | sed -n 3p)" "$OUT/tui.png"
    magick "$OUT/tui.png" -resize '1600x>' -strip "$OUT/tui.png"
    echo "  tui.gif ($(du -h "$OUT/tui.gif" | cut -f1)), tui.png"
}

# ------------------------------------------------------------- composites

compose() {
    echo "Composites:"
    # One window cut into five vertical bands, one theme each.
    set --
    x=0
    band=$(( $(magick identify -format %w "$SRC/theme-aurora.png") / 5 ))
    for t in aurora paper ocean ember highcontrast; do
        magick "$SRC/theme-$t.png" -crop "${band}x+$x+0" +repage "$WORK/band-$t.png"
        set -- "$@" "$WORK/band-$t.png"
        x=$((x + band))
    done
    magick "$@" +append -strip "$OUT/themes.png"
    echo "  themes.png"

    # GitHub social preview: 1280 x 640, logo and tagline left, app right.
    rsvg-convert -w 120 -h 120 packaging/disksight.svg -o "$WORK/logo.png"
    magick "$OUT/usage.png" -resize 720x "$WORK/shot.png"
    magick -size 1280x640 gradient:'#1b1733-#0e0c1c' \
        "$WORK/logo.png" -geometry +72+150 -composite \
        -font DejaVu-Sans-Bold -pointsize 64 -fill '#ece8ff' -annotate +72+340 'DiskSight' \
        -font DejaVu-Sans -pointsize 26 -fill '#b9b2dc' \
        -annotate +74+392 'Disk usage, health,' \
        -annotate +74+428 'speed tests, partitions' \
        -annotate +74+464 'and data recovery' \
        -pointsize 20 -fill '#8d86b4' -annotate +74+520 'Linux · Windows · Rust' \
        \( "$WORK/shot.png" -bordercolor '#2d2850' -border 2 \) -geometry +500+130 -composite \
        "$OUT/social-preview.png"
    echo "  social-preview.png"
}

case "${1:-all}" in
    app) app ;;
    gui) DEST=$SRC/classic; mkdir -p "$DEST"; export DEST; gui ;;
    tui) tui ;;
    compose) compose ;;
    data) demo_data; demo_disk ;;
    all) demo_data; demo_disk; app; tui; compose ;;
    *) echo "usage: $0 [all|app|gui|tui|compose|data]" >&2; exit 2 ;;
esac
