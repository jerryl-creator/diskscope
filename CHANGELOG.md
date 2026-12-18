# Changelog

All notable changes to DiskSight (called diskscope before 0.8.0). The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions
follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.10.0] - 2026-12-18

### Added
- **A new DiskSight app.** Rebuilt with a web interface (Tauri + Svelte):
  drives on the left with their health and free space, the drive's pages
  in the middle, and the details of whatever is selected on the right.
  Every feature of the classic app, with the same safety checks. Released
  as a Windows installer (`DiskSight-<ver>-windows-x64-setup.exe`), a
  portable Windows .exe (`DiskSight-<ver>-windows-x64.exe`, nothing to
  install) and a Linux AppImage.
- **Clone: "What do you want to clone?"** Pick Windows, Linux or
  something else; DiskSight lists the drives that hold that system first
  and shows what to do before copying (shut Windows down fully, have the
  BitLocker key ready, copy from a live USB) and afterwards (unplug the
  old drive, pick the new one in the boot menu). In the new app.
- **Job tray.** Scans, tests, recoveries and clones that are running show
  along the bottom of the window with their progress, on every page; a
  click opens the job's page.

### Changed
- **The egui app is now "DiskSight Classic"** and still ships in the
  Windows zip and Linux tarball for this release. Its Start menu shortcut,
  Installed apps entry and Linux menu entry are renamed so they don't
  clash with the new app; installing this version replaces the old
  shortcut and entry. Both apps share settings and health history.
- **DiskSight Classic: new default layout, drives on the left.** Each drive is listed with
  its health and free space; picking one shows its pages as tabs
  (Overview, Space, Health, Tests, Partitions, Recover). Folders, all
  drives and the recovery tools sit below the list. The icon rail, full
  sidebar and top tabs are still in Appearance.

## [0.9.0] - 2026-12-17

### Fixed
- **Windows: files written just before a partition-table change could be
  lost.** A volume whose drive letter was removed can still hold writes
  in memory, and they were dropped when Windows re-read the new table.
  Every volume on the disk, with or without a letter, is now flushed,
  locked and dismounted first (if a program has files open on one,
  nothing is written). Found by the new Windows CI test.

### Added
- **Camera RAW files in Search by content**: Canon CR2 and CR3, Nikon NEF,
  Sony ARW, Adobe DNG, Olympus ORF, Panasonic RW2, Fujifilm RAF, Pentax
  PEF, Samsung SRW, and plain TIFF. These files have no end marker: their
  length comes from following every directory and data block inside
  them, so a file comes back whole and the preview JPEG inside it is not
  listed as a file of its own. Like photos, they are named by the time
  they were taken.
- **Growing a partition grows its filesystem too**, so the new space can
  be used right away: ext2/3/4 (checked with `e2fsck -f -p`, then
  `resize2fs`) and NTFS (`ntfsresize` after a read-only test run; on
  Windows diskpart `extend filesystem`). The write dialog says what will
  happen to each filesystem; the size the filesystem records is checked
  before and after. Runs in the background after the table is written.
  XFS, Btrfs, FAT and encrypted or LVM partitions are left as they are,
  with what to do instead.
- RAW files show a thumbnail in the photo grid and preview, from the JPEG
  preview the camera stores inside them.

## [0.8.0] - 2026-12-17

### Changed
- **diskscope is now DiskSight.** The programs are `disksight` and
  `disksight-gui`, folders `~/.config/disksight`, `~/.local/share/disksight`,
  `%APPDATA%\disksight` and `%LOCALAPPDATA%\disksight`. On first start the
  old folders (settings, health history, partition-table backups) move
  over; a daily health check set up before is moved to the new name the
  next time the app runs as administrator. The Linux and Windows
  installers remove the old version. `DISKSCOPE_RENDERER` still works.
- **Faster start, less memory**: the desktop app now opens with OpenGL
  on every system (Vulkan / DirectX 12 stay as the fallback). On Linux
  the window opens about 70 ms sooner and the app uses about 65 MB less
  memory.
- The guided start no longer reads every disk's partitions on every
  frame (as admin this meant constant disk reads); it reads them once.
- Less stutter when a big folder scan finishes: finding clean-up
  suggestions no longer copies data for every file, and the old scan is
  freed in the background (the frame where a 350,000-file scan appears
  went from 57 to 24 ms).
- The treemap draws about 20% faster, and admin / sudo checks are no
  longer repeated every frame.
- `DISKSIGHT_PERF=1` prints a startup timeline and frame times
  (`DISKSIGHT_PERF=300` draws 300 frames, prints stats and quits).

### Fixed
- Browser-cache clean-up suggestions were never found with the app in
  Chinese or Malay (the folder name was translated before matching).

### Added
- **File recovery from ext2/3/4** (Linux drives, NAS disks, Raspberry Pi
  and Android SD cards), alongside NTFS, FAT and exFAT. Existing files are
  listed with their folders; deleted ones come back from older copies of
  their inode in the journal, since ext4 wipes a deleted file's block list.
  Names come from removed folder entries, or the file is named by its
  inode with an extension guessed from its contents. Deleted files are
  rated against the block bitmap, and "Deep: search by content" skips the
  space existing files use.

## [0.7.0] - 2026-12-16

### Added
- **SMART and drive details through USB enclosures**: SATA drives via
  standard ATA pass-through (16- or 12-byte), NVMe drives via JMicron
  (JMS583 and similar), ASMedia (ASM2362/2364) and Realtek
  (RTL9210/9211/9220) bridges. Works on Windows too, which before read
  nothing through USB. Drive info shows the route used.
- Rebranded enclosures (an ASUS TUF Gaming A1 with a Realtek chip, say)
  get every bridge tried, and a bridge that fakes a SATA drive but gives
  no SMART is read with its NVMe command instead.
- `diskscope --probe-usb [NAME]` shows what each route answers.
- **Repair bad sectors** (Tests → Surface scan, after a scan that found
  unreadable sectors): writes them so the drive swaps them for spares.
- Sectors that read on a retry keep their data; the rest become zeros,
  and only the unreadable 512-byte sectors are touched, not their
  neighbours in the same 4K sector.
- Every write is read back, and the drive's SMART reallocated / pending
  counts are shown before and after.
- Very slow blocks can be refreshed too (read and written back unchanged).
- Guarded like Clone: not the running system's drive, nothing mounted or
  in use, the same drive as scanned, a tick box and the drive's name
  typed. A failing drive gets a warning to copy the data off first.
- **Languages**: the desktop app is now in Simplified Chinese, Traditional
  Chinese and Malay as well as English, including the messages from drive
  checks, recovery and partitions.
- It follows the system language at first; Appearance → Language picks one
  and remembers it.
- Chinese text uses the system's own font (Microsoft YaHei / JhengHei on
  Windows, Noto Sans CJK on Linux), loaded only when Chinese is chosen.
- Saved settings and health history stay in English, so switching
  language keeps them readable.

## [0.6.0] - 2026-12-11

### Added
- **Clone** (Recovery → Clone, or "Move to a new drive" on the start
  screen): copies a whole drive, or an Image disk file, onto another drive.
  Partitions keep their place; NTFS, FAT, exFAT and ext2/3/4 partitions copy
  only their used space, others are copied whole. The partition table is
  written fresh for the new drive's size, and the last partition can grow
  into the extra room (not a recovery or EFI partition).
- Clone is careful about errors: unreadable sectors are retried
  (ddrescue-style), then written as zeros and listed by partition; a write
  error or an unplugged drive stops it with a clear message; everything
  written is read back from the new drive and compared, which also catches
  fake-capacity drives. The new drive's partition table is cleared first and
  written last, so a stopped or failed copy never looks usable.
- Clone checks first: not the running system, not onto itself, same sector
  size, enough room, the new drive not mounted or failing, and the new drive's
  name typed to confirm. Windows locks the new drive's volumes and stays
  awake during the copy.

### Changed
- Recover files has a friendlier layout: three steps (pick the drive, find
  files, save them) shown at the top; the drive folds into one line with
  Change once files are listed; **Quick** (read the file list) and **Deep**
  (search by content) are two cards that say what each is for, with the
  long explanation under "How does this work?".
- Warnings and notes are tinted cards with a title (the SSD warning can be
  dismissed with Got it); each file carries a Good / Damaged / Erased /
  Overwritten pill in the list and the grid, and the content check sums up
  in the same pills.
- Grid tiles show their tick box on hover (or when ticked) and an accent
  outline when ticked; "Include existing files", "Hide unrecoverable" and
  the select buttons moved into Options.
- The save bar says "different drive" once Save to is usable, and a
  finished recovery shows a card with Open folder and Recover more.
- The same look across the app: warnings, errors and notes are tinted
  cards with a short title instead of coloured lines (Health, Drive info,
  Storage map, Partitions, Tests, Image disk, Lost partitions, Report,
  Usage); "TRIM is supported" and "no SMART data" on USB or virtual drives
  are shown as information, not warnings; Restart as administrator sits in
  the card that needs it.
- Tool pages open with one sentence on what the tool is for; the details
  fold under "How does this work?" (Image disk, Lost partitions, Report,
  Surface scan, Speed).
- The Recovery assistant's "What happened?" cards have an icon each and an
  arrow.
- A guided start: diskscope opens on "What would you like to do?" with
  four big choices (get deleted files back, check a drive's health, free
  up space, move to a new drive). One more question (which drive or folder) leads straight into
  the right page with the work started. "All tools" opens the full app at
  any point, the diskscope name in the sidebar comes back here, and "Show
  this screen when diskscope opens" turns it off.
- A layered look: the sidebar floats as a rounded panel and cards have a
  soft shadow.
- Pages lead with one big answer: Health shows the status in a ring with
  life left, then tiles for temperature, hours, data written and spare;
  Overview says whether the drives are OK and how much space is free;
  Usage shows the folder's size and what kind of file takes the most;
  Recover files shows how many files look intact once checked.
- Dry-run plans (imaging, speed test, fill and verify, cleanup) show their
  steps in a quiet box, with blocking problems and cautions as cards.
- Uses less memory on big jobs: the Recover files photo grid keeps at most
  300 thumbnails (was 1500, up to ~380 MB of graphics memory, which
  integrated graphics take from normal RAM) and drops only those off screen;
  Recover files keeps one copy of each folder's path instead of one per file;
  Usage trims leftover room from its file tree (~12% less on a full disk).

### Fixed
- The tick mark in ticked grid tiles showed as "{E182}" (a broken icon
  code).

## [0.5.0] - 2026-12-11

### Added
- Recover files (GUI): a **photo grid** with thumbnails, read in the
  background for the tiles on screen; erased photos show as such. Picking
  the Images chip switches to it; List / Grid toggles.
- Recover files (GUI): sort by condition ("Best"), size, date or name by
  clicking a column heading (again to reverse); a Modified column.
- Recover files (GUI): **Recover this file** in the preview copies just
  that file to the Save to folder.
- Search by content shows the time left ("about 12 min left") once it has
  run a few seconds (GUI and terminal).
- Recover files (GUI) remembers the Save to folder between runs, if it is
  still there.
- Automated click tests for Recover files (sorting, the photo grid's tick
  boxes, Recover this file), run on every change.

### Changed
- Search by content is about 4x faster on photo-heavy data (1.3 GB/s
  instead of 340 MB/s from cache) and reads each found file from the disk
  once instead of about 2.5 times: the search and the file measurement share
  one buffer, space inside a found file is no longer read, and JPEG data is
  scanned a block at a time. Same files found, same sizes.
- NTFS (Recover files' Read file list, and Disk usage on Windows): the MFT
  is read with four reads in flight and parsed while the next ones load.
  A BitLocker system drive with 589,000 files lists in 4.6 s instead of
  5.9 s.
- Recover files: the list is rebuilt in one pass (half the time on large
  volumes), and the content-check totals no longer scan every file each
  frame.
- File types are told apart without an allocation per file (disk usage
  scans and Recover files).
- Screen readers: the Volume and Copy from pickers and the file and
  partition tick boxes now have names.
- Self-test: the NTFS file list line says where the time went (MFT read
  and its speed, records parsed, volume bitmap, list built).

### Fixed
- Drive health and the self-test in a virtual machine (VirtualBox, VMware,
  QEMU, Hyper-V): a virtual disk is reported as having no SMART data
  instead of a failure ("I/O device error").

## [0.4.1] - 2026-12-08

### Fixed
- Search by content: a file whose end was lost (a ZIP or PDF start with
  its end overwritten, a RIFF or BMP header with a wrong size) no longer
  swallows the files after it; ZIP ends are checked against the central
  directory.
- Search by content finds live recordings (WebM/MKV written by browsers
  and OBS with unknown sizes), and JPEGs ending in a fill byte are measured
  exactly.
- Search by content: hostile sizes in MP4 and Matroska headers can no
  longer crash it or make it loop forever; end markers are searched a block
  at a time (much faster when an end is missing).
- "Free space only" says so when the used-space map could not be read and
  the whole source was searched.
- Recover files: "Hide unrecoverable" also hides the last files the content
  check marks, and on volumes with fewer than 500 deleted files.
- TUI: the `v` preview reads in the background, so a failing disk no longer
  freezes the screen.

## [0.4.0] - 2026-12-08

### Added
- **Previews in Recover files**: a thumbnail for photos, text or hex
  otherwise, and a verdict on whether the content still matches the name
  (catches files erased by TRIM or overwritten, even when rated Good).
  GUI: click a name; TUI: `v`.
- **Search by content** (file carving): photos, videos and documents found
  by their data on a whole disk, partition or image when the filesystem
  is gone. GUI button; TUI `c`.
- `diskscope-gui --recover-image FILE` opens Recover files on an image.
- Search by content names photos and videos by the time they were taken
  (JPEG EXIF, MP4/MOV header), e.g. `2025-07-14 18.03.22.jpg`, and sets
  that as the recovered file's date.
- Search by content on a readable NTFS, FAT or exFAT volume looks only at
  free space: faster, and files that still exist are not "found" again.
- Releases carry signed build-provenance attestations
  (`gh attestation verify`).
- Recover files (GUI): every deleted file's first 4 KiB is checked in the
  background (best-rated first, up to 20,000) and marked ✓ looks intact /
  ⚠ erased or overwritten; "Hide unrecoverable" and "Select all" leave
  the ⚠ ones out. Chips filter by kind with counts (Images, Video,
  Documents…), and a bar pinned at the bottom holds the selection, the
  save folder and the Recover button.

### Fixed
- Recovery pages and Health → History scroll, so the save folder and the
  Recover button can always be reached.
- README: the Windows SmartScreen warning and how to check downloads;
  new screenshots (Recover files with a preview, Health history).

## [0.3.0] - 2026-12-08

### Added
- **FAT12/16/32 and exFAT file recovery** (USB sticks, SD and camera
  cards), next to NTFS: deleted files are found with their long names and
  rated against the FAT or allocation bitmap; exFAT files marked as one
  piece come back exactly. Tested on real mkfs.fat / mkfs.exfat images.
- **Background health checks**: `--check-health` reads every drive,
  saves the reading and notifies the desktop about new problems;
  `--install-health-check` / the History page's "Automatic checks" run it
  daily (systemd timer on Linux, Task Scheduler on Windows).
- File recovery reads unlocked **BitLocker** volumes on Windows through
  their drive letter.

### Fixed
- Windows: raw reads are sector-aligned; the NTFS volume bitmap ("could
  not be read") and partial-cluster reads failed on real disks.
- SMART on USB flash drives and other drives without SMART is reported as
  not supported, not as a failure (the self-test skips it).
- NVMe drive info: Identify Controller data that a storage driver returns
  wrongly (seen with an OEM laptop's driver: zero namespaces, every
  capability "No", TRIM shown as unsupported) is rejected instead of
  shown; TRIM counts as supported when the drive or Windows says so.
- Self-test round trip: reads only the test files' MFT records, so a busy
  system drive reusing them cannot hide the result; tells TRIM (an SSD
  erasing deleted data, random bytes on BitLocker) from a reading bug.

## [0.2.0] - 2026-12-03

### Added
- **Health history**: each SMART read is saved per drive; the Health tab's
  new History page charts temperature, wear, spare and error counters, and
  warns when a counter starts rising, spare drops or wear will run out
  soon. The SMART page shows the top trend; the TUI shows a summary,
  a temperature sparkline and the warnings.
- **Restart as administrator** (GUI sidebar and admin-only pages, `!` in the
  TUI): UAC on Windows, `pkexec` (GUI) or `sudo` (TUI) on Linux, reopening
  the same page and folder.
- Settings, themes, history and reports go to the invoking user's folders
  and stay owned by them when running under `sudo` or `pkexec`.
- Bug report and feature request templates; the bug report asks for the
  `--selftest` report.
- Dependabot for Rust crates and GitHub Actions, and a `cargo audit`
  security check in CI (also run weekly).
- `SECURITY.md` with private vulnerability reporting.

### Changed
- `pin-project-lite` 0.2.18 (yanked) updated to 0.2.19.

## [0.1.1] - 2026-12-03

### Fixed
- The Linux release binaries are built on Ubuntu 22.04 and need glibc 2.35
  or newer, so they run on Ubuntu 22.04+, Debian 12+ and Fedora 36+.
  0.1.0's Linux build needed glibc 2.43 and was withdrawn.

## [0.1.0] - 2026-12-03

First release (withdrawn; use 0.1.1).

### Added
- **Usage**: parallel folder scan shown as a treemap, a sorted list, or the
  largest files with search and filters; cleanup suggestions; move to
  trash. Fast NTFS scans on Windows by reading the master file table.
- **Health**: SMART for NVMe and ATA, drive information (firmware, TRIM,
  link speed, wear) and a storage map of partitions and filesystems.
- **Tests**: read-only surface scan, speed test (sequential and random,
  cache bypassed) and free-space fill & verify, which also detects
  fake-capacity drives.
- **Partitions**: GPT/MBR editor with a dry run, safety checks, automatic
  backups and restore.
- **Recovery**: recovery assistant, disk imaging with a ddrescue-style map,
  lost-partition scan and restore, NTFS deleted-file recovery, and an HTML
  diagnostics report.
- `--selftest`: tries every feature on the real machine and saves a report.
- GUI: 11 themes, follow system light/dark mode, accent colour, text size,
  three sidebar layouts, two densities.
- TUI: the same tabs, keyboard-driven, with five colour themes.
- Fuzz tests for every parser that reads from a disk.

[Unreleased]: https://github.com/jerryl-creator/disksight/compare/v0.10.0...HEAD
[0.10.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.10.0
[0.9.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.9.0
[0.8.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.8.0
[0.7.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.7.0
[0.6.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.6.0
[0.5.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.5.0
[0.4.1]: https://github.com/jerryl-creator/disksight/releases/tag/v0.4.1
[0.4.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.4.0
[0.3.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.3.0
[0.2.0]: https://github.com/jerryl-creator/disksight/releases/tag/v0.2.0
[0.1.1]: https://github.com/jerryl-creator/disksight/releases/tag/v0.1.1
[0.1.0]: https://github.com/jerryl-creator/disksight/commit/38fed0a
