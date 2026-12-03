#!/bin/sh
# Builds diskscope (or, in a release download, uses the included
# binaries) and installs it for the current user (no sudo):
#   ~/.local/bin/{diskscope,diskscope-gui}, icon and menu entries.
# Uninstall: sh packaging/install-linux.sh --uninstall
set -eu
cd "$(dirname "$0")/.."
BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
ICON="$HOME/.local/share/icons/hicolor/scalable/apps/diskscope.svg"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$BIN/diskscope" "$BIN/diskscope-gui" "$APPS/diskscope.desktop" "$APPS/diskscope-tui.desktop" "$ICON"
else
    if [ -f Cargo.toml ]; then
        cargo build --release
        FROM=target/release
    else
        FROM=.
    fi
    install -Dm755 "$FROM/diskscope" "$BIN/diskscope"
    install -Dm755 "$FROM/diskscope-gui" "$BIN/diskscope-gui"
    install -Dm644 packaging/diskscope.svg "$ICON"
    install -Dm644 packaging/diskscope.desktop "$APPS/diskscope.desktop"
    install -Dm644 packaging/diskscope-tui.desktop "$APPS/diskscope-tui.desktop"
fi
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" || true
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
echo "done"
