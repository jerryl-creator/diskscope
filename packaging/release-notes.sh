#!/bin/sh
# Prints the release description for a version: its CHANGELOG.md section
# plus how to check the downloads. Used by the release workflow:
#   sh packaging/release-notes.sh 0.4.0 > notes.md
set -eu
VERSION=${1:?usage: release-notes.sh VERSION [FILE_VERSION]}
# Version in the download names: a pre-release (0.10.0-rc.1) uses its
# version's CHANGELOG section (0.10.0) but names files after the tag.
FILEVER=${2:-$VERSION}
cd "$(dirname "$0")/.."
REPO=${GITHUB_REPOSITORY:-jerryl-creator/disksight}

# CHANGELOG.md wraps lines at ~72 columns, but GitHub release pages keep
# every line break: join each bullet's (and paragraph's) continuation
# lines so the text fills the page width. Code blocks are left alone.
unwrap() {
  awk '
    /^```/ { flush(); print; code = !code; next }
    code { print; next }
    /^$/ { flush(); print; next }
    /^[-*] |^#|^[0-9]+\. / { flush(); buf = $0; next }
    /^ +[^ ]/ && buf != "" { sub(/^ +/, ""); buf = buf " " $0; next }
    buf != "" && !/^ / { buf = buf " " $0; next }
    { flush(); buf = $0 }
    function flush() { if (buf != "") print buf; buf = "" }
    END { flush() }
  '
}

SECTION=$(awk -v h="## [$VERSION]" '
  index($0, h) == 1 { on = 1; next }
  on && /^## \[/ { exit }
  on && /^\[[^]]*\]: / { exit }
  on { print }
' CHANGELOG.md | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}' | unwrap)

if [ -z "$SECTION" ]; then
  echo "CHANGELOG.md has no \"## [$VERSION]\" section" >&2
  exit 1
fi

cat <<NOTES
$SECTION

### Downloads
**DiskSight**, the new app:
- **Windows**: \`DiskSight-$FILEVER-windows-x64-setup.exe\`, a per-user installer (no admin needed). Or \`DiskSight-$FILEVER-windows-x64.exe\`, the same app as one portable file: no install, just run it (needs WebView2, which Windows 10 and 11 already have). SmartScreen may warn because they are not code-signed: *More info → Run anyway*.
- **Linux** (x86-64): \`DiskSight-$FILEVER-linux-x86_64.AppImage\`, make it executable (\`chmod +x\`) and run it.

**DiskSight Classic** (the egui app) and the terminal app:
- **Windows**: \`disksight-$FILEVER-windows-x64.zip\`, unzip, then run \`disksight-gui.exe\` (or \`install.cmd\` to add it to the Start menu).
- **Linux** (x86-64, glibc 2.35+): \`disksight-$FILEVER-linux-x64.tar.gz\`, unpack, then run \`sh packaging/install-linux.sh\`.

Check a download: compare it with \`SHA256SUMS.txt\`, or verify that it was built here from this tag:
\`\`\`
gh attestation verify DiskSight-$FILEVER-windows-x64-setup.exe --repo $REPO
\`\`\`
NOTES
