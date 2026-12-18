# DiskSight

*Formerly **diskscope**. Updating keeps everything: settings, health
history, partition-table backups and the daily health check move over on
first start, and the installers remove the old version.*

[![CI](https://github.com/jerryl-creator/disksight/actions/workflows/ci.yml/badge.svg)](https://github.com/jerryl-creator/disksight/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Disk usage, drive health, speed tests, partition editing and data
recovery for **Linux and Windows**, written in Rust.
One core library, three front ends:

| binary          | what                                    |
|-----------------|-----------------------------------------|
| `disksight-app` | **DiskSight**, the desktop app (Tauri + Svelte): drives on the left, the drive's pages in the middle, details on the right |
| `disksight-gui` | **DiskSight Classic**, the previous desktop app (egui); still shipped for this transition |
| `disksight`     | terminal UI (ratatui), keyboard-driven  |

![DiskSight: drives on the left, a treemap of a folder with cleanup suggestions in the middle, and its details on the right](docs/images/usage.png)

## Download

Prebuilt binaries are on the
[Releases](https://github.com/jerryl-creator/disksight/releases) page.

**DiskSight** (the new app):

- **Windows:** `DiskSight-<ver>-windows-x64-setup.exe`. A per-user
  installer, no admin needed. Needs the WebView2 runtime, which Windows 10
  and 11 already have; the installer fetches it if it is missing.
  Or `DiskSight-<ver>-windows-x64.exe`: the same app as one portable
  file, nothing to install; keep it anywhere and run it.
- **Linux:** `DiskSight-<ver>-linux-x86_64.AppImage`. Make it executable
  (`chmod +x`) and run it.

**DiskSight Classic and the terminal app** (for this transition):

- **Windows:** `disksight-<ver>-windows-x64.zip`. Unzip and run
  `install.cmd` (per-user, no admin needed), or run the `.exe` files directly.
- **Linux:** `disksight-<ver>-linux-x64.tar.gz`. Unpack and run
  `sh packaging/install-linux.sh`. Runs on distros with glibc 2.35 or newer
  (Ubuntu 22.04+, Debian 12+, Fedora 36+, current Arch and openSUSE).

Both apps can be installed side by side; they share settings and health
history.

`SHA256SUMS.txt` lists the checksums. To build from source, see
[Build & run](#build--run).

**Windows "protected your PC" warning.** The `.exe` files are not
code-signed (a certificate costs a yearly fee), so on first start Windows
SmartScreen may say *Windows protected your PC*. Click **More info → Run
anyway**. To check that a download is the one built by this repository's
release workflow, compare its SHA-256 (`certutil -hashfile <file> SHA256`
in a Command Prompt) with `SHA256SUMS.txt`.

**Verifying a download.** From 0.4.0 on, every release file carries a
signed build-provenance attestation: proof that this repository's release
workflow built it, and from which commit. With the GitHub CLI:

```bash
gh attestation verify DiskSight-<ver>-windows-x64-setup.exe -R jerryl-creator/disksight
```

> **Read this first.** DiskSight can rewrite partition tables and fill a
> drive with test data. Every such action is a dry run first and is guarded
> (see [Safety](#safety)), but no tool replaces a backup. If a drive holds
> data you cannot lose and it is failing, **image it first** (Recovery →
> Image) and work on the image.

## Screenshots

<table>
  <tr>
    <td><img src="docs/images/recover.png" alt="Recover files on a camera card: deleted photos found, checked and shown as thumbnails"></td>
    <td><img src="docs/images/history.png" alt="Health history: rising media errors flagged, with a chart"></td>
  </tr>
  <tr>
    <td align="center"><b>Recover files</b>: deleted photos on a card, checked and previewed before recovering</td>
    <td align="center"><b>Health history</b>: warns when a counter starts rising</td>
  </tr>
  <tr>
    <td><img src="docs/images/files.png" alt="Files: the largest files below a folder, with search and filters"></td>
    <td><img src="docs/images/partitions.png" alt="Partition editor on a disk image: a new partition queued as a dry run"></td>
  </tr>
  <tr>
    <td align="center"><b>Files</b>: largest files, search, type and age filters</td>
    <td align="center"><b>Partitions</b>: queued edits, nothing written until you confirm</td>
  </tr>
  <tr>
    <td><img src="docs/images/assistant.png" alt="Recovery assistant: pick what happened"></td>
    <td><img src="docs/images/appearance.png" alt="Settings: 11 themes and 4 languages"></td>
  </tr>
  <tr>
    <td align="center"><b>Recovery</b>: an assistant picks the right tool</td>
    <td align="center"><b>Settings</b>: 11 themes, English, 简体中文, 繁體中文, Bahasa Melayu</td>
  </tr>
</table>

The terminal UI has the same tabs and works over SSH:

![DiskSight TUI: browsing folders, drives, tests, recovery and themes](docs/images/tui.gif)

Same window in Aurora, Paper, Ocean, Ember and High contrast:

![Five themes](docs/images/themes.png)

Screenshots are made from a demo folder and disk image by
[`docs/make-screenshots.sh`](docs/make-screenshots.sh). They show the new
DiskSight app; DiskSight Classic has the same pages in an egui window.

## Features

- **Usage** – parallel folder-size scan shown as a treemap (tiles sized by
  space, coloured by file type, click to zoom), a sorted list, or **Files**:
  the largest files below a folder with name search and type / age filters.
  On Windows, as Administrator, NTFS drives are scanned by reading the
  master file table directly (much faster), falling back to a normal scan;
  drill down,
  move to trash. Counts on-disk blocks, never follows symlinks, counts
  hard links once, stays on one filesystem.
- **Cleanup** – a banner in Usage shows what can safely go: temp folders,
  browser and app caches, crash dumps, build output (`target/` next to
  `Cargo.toml`, `node_modules/` next to `package.json`), and installers or
  archives in Downloads untouched for 30 days. Review with checkboxes; items
  go to the trash after a dry-run summary.
- **Selection** – Ctrl+click tiles or rows to select several, then trash
  them together; "Show in Explorer / file manager"; drop a folder on the
  window to scan it. A details panel beside the treemap shows the selection's
  size, file types and largest files.
- **Drives** – disks, partitions, filesystem, mount, free space,
  logical/physical sector size, bus (NVMe/SATA/USB), system-disk tag.
- **Health** – native SMART: NVMe health log and ATA attributes and thresholds.
  No smartctl needed.
  - **USB enclosures** – SMART and drive details of the drive inside, through
    the bridge chip: standard ATA pass-through (SAT-16 / SAT-12) for SATA
    drives, and the JMicron, ASMedia and Realtek commands for NVMe drives.
    The first route that answers is remembered; drive info shows which one.
    Flash drives and enclosures that pass nothing are reported as such.
  - **History** – every SMART read is saved (at most hourly unless something
    changed), per drive by model and serial, in `~/.local/share/disksight/history`
    or `%LOCALAPPDATA%\disksight\history`. Charts of temperature, wear,
    spare and each error counter, and warnings when a counter starts rising
    (reallocated / pending sectors, media errors: back up; CRC errors: check
    the cable), when spare drops, or when wear will run out within two years.
  - **Automatic checks** – `disksight --install-health-check` (or the
    History page, as admin) runs `--check-health` daily: a systemd timer
    on Linux, a Task Scheduler task on Windows. It saves a reading for
    every drive and shows a desktop notification when a new problem
    appears. `--remove-health-check` turns it off.
- **Tests** tab:
  - **Surface scan** – read-only scan of a whole disk. Each 1 MiB block is
    read uncached and timed, and failed blocks are re-read per sector to
    list bad LBAs.
  - **Repair bad sectors** (desktop app, under a finished surface scan) –
    writes the unreadable sectors so the drive swaps them for spares.
    A sector that reads on a retry is written back with its own data; the
    rest become zeros (only the unreadable 512-byte sectors, not their
    readable neighbours in the same 4K sector). Every write is read back,
    and SMART's reallocated / pending counts are shown before and after.
    Optionally refreshes very slow blocks (read and written back unchanged).
  - **Speed** – sequential 1 MiB and random 4 KiB read/write (1 and 8
    threads) on a temporary test file, bypassing the OS cache, with a
    write-speed curve that shows when an SSD's fast cache runs out.
  - **Fill & verify** – fills free space with position-dependent test data,
    reads it all back and checks every byte. Catches fake-capacity USB
    sticks and SD cards, bad areas and data that changes after writing.
    Existing files are never touched; the test files are deleted afterwards.
- **Preallocate** – reserve blocks for a new file (`fallocate` /
  `FileAllocationInfo`).
- **Partitions** (v2) – edit GPT and MBR tables on a disk or a disk-image
  file: new table, create, delete, grow, change type, rename, boot flag.
  You can restore any earlier table from its backup.
- **Drive info** (Health tab) – firmware, TRIM, write cache, link speed
  (PCIe / SATA / USB, with a warning when the link runs slower than the
  drive supports), NVMe namespaces, block formats and power states, ATA
  rotation rate, NCQ and security state, and endurance: life used, data
  written and a projection of the life left.
- **Storage map** (Health tab) – the partition table, every partition's
  filesystem (found from its first bytes), label, ID and alignment, the
  layers above it (LUKS, LVM, RAID, BitLocker), unallocated gaps, and
  warnings such as a filesystem larger than its partition.

### Recovery tab

- **Assistant** – pick what happened (deleted files, a partition
  disappeared, a failing drive, a drive that does not show up, checking a
  drive) and follow safe steps in the right order. The steps adapt to the
  disk, for example an SSD with TRIM or a drive with SMART warnings.
- **Image disk** – ddrescue-style copy of a disk or partition to an image
  file: readable areas first, then failed blocks sector by sector, then
  retries. Stop and resume at any time; the `.map` file uses GNU ddrescue's
  format. Refuses to save onto the disk being copied.
- **Lost partitions** – reads the backup GPT and looks for filesystem
  headers (NTFS, FAT, exFAT, ext2/3/4, XFS, Btrfs, F2FS, swap, LUKS, LVM,
  BitLocker, ReFS, HFS+, APFS) at every 1 MiB and at old cylinder
  boundaries. It also finds an NTFS partition whose first sector is gone
  from its backup boot sector. Restoring is queued in the Partitions view,
  with the usual dry run and table backup. The original disk ID is kept so
  Windows boot entries stay valid.
- **Recover files** – NTFS, FAT12/16/32, exFAT (USB sticks, SD and
  camera cards) and ext2/3/4 (Linux drives, NAS disks, Raspberry Pi cards): lists every file the filesystem still describes, deleted
  or not, and rates each deleted one by checking its clusters against the
  volume bitmap or FAT (good, partly or fully overwritten). On FAT a deleted
  file is read as one piece from its first cluster (true for most files);
  the lost first letter comes back from the long name. On exFAT most
  deleted files are exact. ext4 wipes a deleted file's block list, so it
  comes back from older copies in the filesystem journal (recent deletions;
  older ones may turn up by content), with its name from the folder's
  leftover entries. On Windows, unlocked BitLocker drives are read
  through their drive letter. **Preview** any file before recovering it:
  a thumbnail for photos, text or a hex dump otherwise, and a verdict on
  whether the data still looks like the file its name says (a `.jpg` that
  no longer starts like a JPEG, or reads as all zeros, was overwritten or
  erased by TRIM). The GUI checks every deleted file this way in the
  background (✓ / ⚠), shows photos as a **thumbnail grid**, filters by
  kind and sorts by condition, size, date or name. **Search by content** finds photos, videos and
  documents (JPEG, PNG, GIF, BMP, MP4/MOV/HEIC, AVI, WAV, WebP, MKV, PDF,
  ZIP/DOCX/XLSX/PPTX, TIFF and camera RAW: CR2, CR3, NEF, ARW, DNG, ORF,
  RW2, RAF, PEF, SRW) by their data when the filesystem is gone: a
  formatted card, a "RAW" drive, a whole disk or image. Copies the chosen
  files to a folder on another drive, keeping folders and dates. Works on
  disks and on images made with Image disk
  (`disksight-gui --recover-image FILE` opens one directly).
- **Report** – one self-contained HTML file with every drive's health,
  SMART attributes, details and storage map, plus this session's scans.

## Safety

Every operation that writes is a two-step **dry run → confirm**:

- *Trash* shows path, size and file count. It refuses filesystem roots and
  your home folder, and items can be restored from the trash.
- *Preallocate* shows the free space before and after. It never overwrites
  an existing file and always leaves max(1 %, 256 MiB) free.
- *Speed* and *Fill & verify* only create their own files in a new folder
  and delete them at the end, also when stopped. Boot / EFI partitions and
  drives SMART reports as failing are refused; a safety margin of free
  space is always kept.
- *Surface scan*, *SMART*, *drive info*, *storage map*, *imaging*, the
  *lost-partition scan* and *file recovery* only read the source disk.
  Images and recovered files must go to a different drive; this is checked
  before starting. On an SSD with TRIM, deleted files are usually gone for
  good, and DiskSight says so.
- *Repair bad sectors* writes only the sectors the scan listed, in whole
  physical sectors, uncached, each read back. It refuses the running
  system's drive, mounted partitions (Windows: takes them offline) and
  drives in use by LVM / RAID, checks it is still the same drive, and
  needs a tick box plus the drive's name typed. A failing drive gets a
  plain warning to copy the data off first.
- *Partitions*: edits are queued and shown as a list. Nothing is written
  until you review the plan and confirm it. Before writing, DiskSight checks:
  - **Blocked:** the system disk, any mounted partition (swap and drive
    letters included), and partitions used by LVM, LUKS or RAID. On Linux
    the device is also opened with `O_EXCL`, so the kernel refuses if
    anything holds it.
  - **Refused:** writing if the table on disk changed since you read it,
    shrinking (it would cut off data), and overwriting sector 0 when it
    holds unknown data.
  - **Backup:** the first and last MiB of the disk (MBR plus both GPT
    copies) are saved to a `.ptbak` file before every write and every
    restore. Backups are kept in `~/.local/share/disksight/backups` or
    `%LOCALAPPDATA%\disksight\backups`.
  - **Verify:** the new table is checked in memory, written, re-read by
    the OS, then read back from disk and compared.
  - **Scope:** partitions are never moved or shrunk, and filesystems are
    never created.
  - **Growing a filesystem:** when a partition grows, the filesystem
    inside grows with it after the table is written: ext2/3/4 with
    `e2fsck -f -p` then `resize2fs`, NTFS with an `ntfsresize` test run
    then the real one (on Windows: diskpart `extend filesystem`). Its
    size is read before and after, and the write dialog lists what will
    happen first. XFS, Btrfs, FAT and containers (LUKS, LVM, BitLocker)
    are left as they are, with what to do instead.

## Build & run

```bash
cargo build --release
./target/release/disksight [PATH]
./target/release/disksight-gui [PATH] [--tab overview|usage|health|tests|partitions|recovery|…]
                              [--image FILE] [--theme aurora|midnight|ocean|…] [--renderer glow|wgpu]
```

Install for your user on Linux (binaries in `~/.local/bin`, icon and menu
entries for KDE/GNOME; no sudo):

```bash
sh packaging/install-linux.sh              # or --uninstall
```

Windows package (zip with a per-user installer: Start menu shortcuts and an
entry in Installed apps, no admin needed), built from Linux:

```bash
sh packaging/make-windows-zip.sh           # -> target/dist/disksight-<ver>-windows-x64.zip
```

NTFS reader check against a real NTFS image (needs `ntfs-3g` for `mkntfs`):

```bash
sh packaging/test-ntfs-real.sh
```

Appearance (palette icon, or `--tab appearance`): 11 themes (Aurora,
Midnight, Graphite, Frost, Ocean, Forest, Ember, Paper, Sand, Mint, High
contrast), **Match system light/dark mode** (pick one dark and one light
theme; on by default on first run), an accent colour (theme's own, 8
presets or any colour), text size (also Ctrl + / Ctrl − / Ctrl 0),
drives list / icon rail / full sidebar / top tabs, comfortable or compact, details panel
on/off.

Languages: English, Simplified Chinese (简体中文), Traditional Chinese
(繁體中文) and Malay (Bahasa Melayu), in the desktop app. It follows the
system language at first; Appearance → Language changes it. Chinese uses
the system's own font (Microsoft YaHei / JhengHei on Windows, Noto Sans
CJK on Linux). The terminal version is English only for now.

TUI themes: Terminal (your terminal's colours), Dark, Light, High contrast
and No colour. **Ctrl+T** cycles and saves them (`~/.config/disksight/tui`);
`disksight --theme light` picks one for a single run. With `NO_COLOR` set
and nothing saved, the TUI starts without colour.

Settings (theme, accent, text size, layout, Usage view mode, last folder) are saved as soon as they
change in `~/.config/disksight/settings` or `%APPDATA%\disksight\settings`.

SMART, drive info, the storage map, the surface scan and the recovery
tools need raw disk access. **Restart as admin** (sidebar, or the button
where admin is needed) reopens the GUI on the same page with administrator
rights: the UAC prompt on Windows, the desktop password dialog (`pkexec`)
on Linux. In the TUI, press `!` (sudo in the same terminal, or UAC).
Settings, history and reports still go to your own folders.

By hand: *Run as administrator* on Windows; on Linux,
`sudo ~/.local/bin/disksight` for the TUI and, for the GUI, keep the
display variables so it can open a window:

```bash
sudo --preserve-env=WAYLAND_DISPLAY,XDG_RUNTIME_DIR,DISPLAY,XAUTHORITY ~/.local/bin/disksight-gui
```

Windows cross-build from Linux: `rustup target add x86_64-pc-windows-gnu`
and then `cargo build --release --target x86_64-pc-windows-gnu`. This needs
the mingw-w64 toolchain.

## TUI keys

`1-6`/`Tab` switch view · `?` help · `q` quit · `Ctrl+T` colour theme ·
`!` restart as administrator ·
Usage: `↑↓ → ←`, `d` trash, `n` sort, `r` rescan ·
Drives: `⏎` health, `s` surface · Tests: `s` surface, `b` speed,
`v` fill & verify, `⏎` dry run then `⏎` start, `x` stop ·
`p` preallocate (anywhere) ·
Partitions: `n` new (on free space), `d` delete, `g` grow, `t` type,
`e` name, `b` boot flag, `T` new table, `u` undo, `c` clear, `w` write…,
`o` open image, `O` back to disks, `R` restore backup ·
Recovery: `a` assistant, `i` drive info, `m` storage map, `d` image disk,
`l` lost partitions, `f` recover files, `r` report.

GUI shortcuts: `--tab speed|verify|drive-info|storage-map|recovery|image|lost|files|report|appearance`.

### Self-test

```bash
sudo ./target/release/disksight --selftest
```

Tries every feature on this machine (SMART, drive info, storage map, raw
reads, imaging of the first 32 MiB, lost-partition scan, NTFS file
listing, a real NTFS delete-and-recover round trip, speed test, fill &
verify, report) and saves a pass/fail list to Documents. Disks are only
read; temporary files are removed. On Windows run `disksight.exe
--selftest` from a Command Prompt opened as Administrator.

### Practise on an image first

```bash
truncate -s 2G practice.img          # sparse, uses no space
./target/release/disksight-gui --tab partitions --image practice.img
```

## Tests

```bash
cargo test --workspace                        # unit and integration tests
cargo clippy --workspace --all-targets -- -D warnings
```

The tests build small disk images in `target/ptest` and never touch real
disks. `crates/core/src/fuzz.rs` feeds random and corrupted bytes to every
parser that reads from a disk (NTFS, partition tables, filesystem headers,
drive identify data, imaging maps, backups) and fails on any panic; set
`DISKSIGHT_FUZZ_SEED=<n>` to try other inputs. CI runs everything on Linux
and Windows; pushing a `v*` tag builds and publishes a release.

## Layout

```
crates/core   scan, drives, smart, surface, prealloc, trash, units (+ win.rs FFI)
              identity, fsprobe, layout, imaging, lost, recover, report,
              assistant, bench, verify, selftest, rawio (shared raw I/O),
              remap (bad-sector repair), fault (debug-only simulated drive),
              task, fuzz.rs (robustness tests)
              partition/  mod.rs (model, ops, editor), io.rs (read/write,
                          backup, restore), safety.rs (blockers), tests.rs
crates/tui    app.rs (state/keys), parts.rs (partitions tab), rescue.rs
              (recovery tab), checks.rs (speed, verify), ui.rs (drawing)
crates/gui    main.rs, parts.rs (partitions view), recovery.rs, info.rs, checks.rs, theme.rs (palette, fonts),
              widgets.rs (layout bar, ring), icons.rs + assets/ (Phosphor, MIT)
```

## Roadmap

- Carving fragmented files.

## Contributing

Bug reports and ideas are welcome: [open an issue](https://github.com/jerryl-creator/disksight/issues/new/choose).
For bugs, please attach the `--selftest` report. Security problems
(anything that could damage data) go through
[private reporting](SECURITY.md), not public issues. Changes between
versions are in the [changelog](CHANGELOG.md).

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE),
at your option. The bundled Phosphor icon font is MIT licensed.

Unless you explicitly state otherwise, any contribution you submit for
inclusion in this project shall be dual licensed as above, without any
additional terms or conditions.
