#!/bin/sh
# Prints the release description for a version: its CHANGELOG.md section
# plus how to check the downloads. Used by the release workflow:
#   sh packaging/release-notes.sh 0.4.0 > notes.md
set -eu
VERSION=${1:?usage: release-notes.sh VERSION}
cd "$(dirname "$0")/.."
REPO=${GITHUB_REPOSITORY:-jerryl-creator/diskscope}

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
- **Windows**: \`diskscope-$VERSION-windows-x64.zip\`, unzip, then run \`diskscope-gui.exe\` (or \`install.cmd\` to add it to the Start menu). SmartScreen may warn because the exe is not code-signed: *More info → Run anyway*.
- **Linux** (x86-64, glibc 2.35+): \`diskscope-$VERSION-linux-x64.tar.gz\`, unpack, then run \`sh packaging/install-linux.sh\`.

Check a download: compare it with \`SHA256SUMS.txt\`, or verify that it was built here from this tag:
\`\`\`
gh attestation verify diskscope-$VERSION-windows-x64.zip --repo $REPO
\`\`\`
NOTES
