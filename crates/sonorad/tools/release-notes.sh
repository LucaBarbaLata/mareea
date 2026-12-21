#!/bin/sh
# Prints a release's notes: what the commits since the release before added, fixed and made faster, from their
# subjects ("feat(sonorad): remember the queue" becomes "- remember the queue" under Added).
# usage: release-notes.sh v1.4.0
set -e
TAG=$1
BEFORE=$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$TAG^" 2>/dev/null || true)

# the commits of one kind, under a heading, or nothing without any
part() {
  lines=$(git log --no-merges --format=%s "$BEFORE..$TAG" | sed -nE "s/^$1(\([^)]*\))?!?: /- /p")
  [ -z "$lines" ] || printf '## %s\n\n%s\n\n' "$2" "$lines"
}

if [ -z "$BEFORE" ]; then
  printf 'The first release of Mareea on its own.\n\n'
else
  part feat Added
  part fix Fixed
  part perf Faster
fi
cat <<'NOTES'
## Install

For a rooted LG TV. Either way, Mareea then shows up in the TV's app list:

- **Homebrew Channel**, which also offers the updates: in its settings, *Add repository* with
  `https://raw.githubusercontent.com/LucaBarbaLata/mareea/repo/apps.json`
- **webOS Dev Manager** on a computer: download the `.ipk` below, then *Apps › Install*
NOTES
