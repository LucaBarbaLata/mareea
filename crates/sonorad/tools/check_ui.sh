#!/bin/sh
# Whether the TV can read the UI: its engine is Chromium 79, which takes no newer JavaScript than ES2019 and drops CSS it
# does not know without a word. Needs node; acorn is fetched by npx.
set -e
cd "$(dirname "$0")/../ui"
python3 ../tools/join_ui.py
# the parts first: each is a script of its own, and an error names the file it is in
for file in ../ui-src/*.js app.js splash.js; do
  npx --yes acorn@8.15.0 --ecma2019 --silent "$file" || { echo "$file: the TV cannot read this"; exit 1; }
done
if grep -nE '\.(replaceAll|at|findLast|findLastIndex)\(|Object\.hasOwn|structuredClone' ../ui-src/*.js splash.js; then
  echo "the TV has none of these"; exit 1
fi
if grep -nE '(^|[ ;{])(inset|aspect-ratio|translate|scale|rotate) *:|:(is|where|has|focus-visible)\b|@container|@layer' app.css splash.css; then
  echo "the TV's Chromium knows none of these"; exit 1
fi
echo "the UI is fit for Chromium 79"
