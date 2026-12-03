#!/bin/sh
# Checks the NTFS MFT reader against a real NTFS volume (Linux).
# Needs mkntfs (sudo pacman -S ntfs-3g) and udisks (loop mount without sudo).
set -eu
cd "$(dirname "$0")/.."
command -v mkntfs >/dev/null || { echo "mkntfs not found: install ntfs-3g first (sudo pacman -S ntfs-3g)"; exit 1; }
WORK=$(mktemp -d)
IMG="$WORK/ntfs.img"
truncate -s 512M "$IMG"
mkntfs -F -Q -q -L dstest "$IMG"
LOOP=$(udisksctl loop-setup --no-user-interaction -f "$IMG" | sed -n 's/.* as \(\/dev\/loop[0-9]*\)\.*$/\1/p')
cleanup() { udisksctl unmount -b "$LOOP" >/dev/null 2>&1 || true; udisksctl loop-delete -b "$LOOP" >/dev/null 2>&1 || true; rm -rf "$WORK"; }
trap cleanup EXIT
MNT=$(udisksctl mount --no-user-interaction -b "$LOOP" | sed -n 's/^Mounted .* at \(.*\)$/\1/p')
echo "mounted $LOOP at $MNT"

# Content: nested folders, many small files (grows the MFT), big files,
# a long name, unicode, an empty file, a hard link.
mkdir -p "$MNT/Games/Big Game/maps" "$MNT/Photos/2024" "$MNT/Unicodé ✓"
head -c 50000000 /dev/zero > "$MNT/Games/Big Game/data.pak"
head -c 1234567 /dev/urandom > "$MNT/Photos/2024/beach.jpg"
head -c 3 /dev/zero > "$MNT/tiny.txt"
: > "$MNT/empty.bin"
head -c 777 /dev/zero > "$MNT/Unicodé ✓/naïve.txt"
head -c 4096 /dev/zero > "$MNT/a-very-long-file-name-that-is-well-over-one-hundred-characters-long-to-test-name-handling-in-mft-records.iso"
i=0; while [ $i -lt 3000 ]; do head -c $((i % 900)) /dev/zero > "$MNT/Games/Big Game/maps/m$i.dat"; i=$((i+1)); done
ln "$MNT/Photos/2024/beach.jpg" "$MNT/Photos/hardlink-beach.jpg" 2>/dev/null || true
sync
(cd "$MNT" && find . -type f -printf '%P\t%s\n') > "$WORK/manifest.txt"
udisksctl unmount -b "$LOOP" >/dev/null
sync

DISKSCOPE_NTFS_IMAGE="$IMG" DISKSCOPE_NTFS_MANIFEST="$WORK/manifest.txt" \
    cargo test -q -p diskscope-core --release real_ntfs_image -- --ignored --nocapture
