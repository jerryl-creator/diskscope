#!/bin/sh
# Builds the Windows release and packs target/dist/diskscope-<version>-windows-x64.zip
# Needs: rustup target x86_64-pc-windows-gnu, mingw-w64 (gcc + windres), python3.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --target x86_64-pc-windows-gnu
OUT=target/dist/diskscope-$VERSION-windows-x64
rm -rf "$OUT" "$OUT.zip"
mkdir -p "$OUT"
cp target/x86_64-pc-windows-gnu/release/diskscope-gui.exe target/x86_64-pc-windows-gnu/release/diskscope.exe "$OUT/"
cp packaging/windows/install.cmd packaging/windows/uninstall.ps1 LICENSE-MIT LICENSE-APACHE "$OUT/"
sed "s/__VERSION__/$VERSION/" packaging/windows/install.ps1 > "$OUT/install.ps1"
sed "s/__VERSION__/$VERSION/" packaging/windows/README.txt | sed 's/$/\r/' > "$OUT/README.txt"
(cd target/dist && python3 -m zipfile -c "diskscope-$VERSION-windows-x64.zip" "diskscope-$VERSION-windows-x64/")
echo "target/dist/diskscope-$VERSION-windows-x64.zip"
