#!/bin/sh
# Builds the Windows release and packs target/dist/disksight-<version>-windows-x64.zip
# Needs: rustup target x86_64-pc-windows-gnu, mingw-w64 (gcc + windres), python3.
set -eu
cd "$(dirname "$0")/.."
# VERSION may be set (a pre-release tag's version); else Cargo.toml's.
VERSION=${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
cargo build --release --target x86_64-pc-windows-gnu -p disksight -p disksight-gui
OUT=target/dist/disksight-$VERSION-windows-x64
rm -rf "$OUT" "$OUT.zip"
mkdir -p "$OUT"
cp target/x86_64-pc-windows-gnu/release/disksight-gui.exe target/x86_64-pc-windows-gnu/release/disksight.exe "$OUT/"
cp packaging/windows/install.cmd packaging/windows/uninstall.ps1 LICENSE-MIT LICENSE-APACHE "$OUT/"
sed "s/__VERSION__/$VERSION/" packaging/windows/install.ps1 > "$OUT/install.ps1"
sed "s/__VERSION__/$VERSION/" packaging/windows/README.txt | sed 's/$/\r/' > "$OUT/README.txt"
(cd target/dist && python3 -m zipfile -c "disksight-$VERSION-windows-x64.zip" "disksight-$VERSION-windows-x64/")
echo "target/dist/disksight-$VERSION-windows-x64.zip"
