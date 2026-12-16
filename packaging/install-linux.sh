#!/bin/sh
# Builds DiskSight (or, in a release download, uses the included
# binaries) and installs it for the current user (no sudo):
#   ~/.local/bin/{disksight,disksight-gui}, icon and menu entries.
# Uninstall: sh packaging/install-linux.sh --uninstall
set -eu
cd "$(dirname "$0")/.."
BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
ICON="$HOME/.local/share/icons/hicolor/scalable/apps/disksight.svg"

# Before 0.8 the app was called diskscope: remove that install so the
# menu has one entry (settings and history move over on first start).
OLD_ICON="$HOME/.local/share/icons/hicolor/scalable/apps/diskscope.svg"
rm -f "$BIN/diskscope" "$BIN/diskscope-gui" "$APPS/diskscope.desktop" "$APPS/diskscope-tui.desktop" "$OLD_ICON"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$BIN/disksight" "$BIN/disksight-gui" "$APPS/disksight.desktop" "$APPS/disksight-tui.desktop" "$ICON"
else
    if [ -f Cargo.toml ]; then
        cargo build --release
        FROM=target/release
    else
        FROM=.
    fi
    install -Dm755 "$FROM/disksight" "$BIN/disksight"
    install -Dm755 "$FROM/disksight-gui" "$BIN/disksight-gui"
    install -Dm644 packaging/disksight.svg "$ICON"
    install -Dm644 packaging/disksight.desktop "$APPS/disksight.desktop"
    install -Dm644 packaging/disksight-tui.desktop "$APPS/disksight-tui.desktop"
fi
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" || true
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
echo "done"
