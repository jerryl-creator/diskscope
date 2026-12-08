#!/bin/sh
# Prints the release description for a version: its CHANGELOG.md section
# plus how to check the downloads. Used by the release workflow:
#   sh packaging/release-notes.sh 0.4.0 > notes.md
set -eu
VERSION=${1:?usage: release-notes.sh VERSION}
cd "$(dirname "$0")/.."
REPO=${GITHUB_REPOSITORY:-jerryl-creator/diskscope}

SECTION=$(awk -v h="## [$VERSION]" '
  index($0, h) == 1 { on = 1; next }
  on && /^## \[/ { exit }
  on && /^\[[^]]*\]: / { exit }
  on { print }
' CHANGELOG.md | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}')

if [ -z "$SECTION" ]; then
  echo "CHANGELOG.md has no \"## [$VERSION]\" section" >&2
  exit 1
fi

cat <<NOTES
$SECTION

### Downloads
- **Windows**: \`diskscope-$VERSION-windows-x64.zip\`, unzip, then run \`diskscope-gui.exe\`
  (or \`install.cmd\` to add it to the Start menu).
  SmartScreen may warn because the exe is not code-signed: *More info → Run anyway*.
- **Linux** (x86-64, glibc 2.35+): \`diskscope-$VERSION-linux-x64.tar.gz\`, unpack, then run \`sh packaging/install-linux.sh\`.

Check a download: compare it with \`SHA256SUMS.txt\`, or verify that it was built
here from this tag:
\`\`\`
gh attestation verify diskscope-$VERSION-windows-x64.zip --repo $REPO
\`\`\`
NOTES
