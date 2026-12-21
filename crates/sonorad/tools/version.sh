#!/bin/sh
# Sets Mareea's version, which its IPK and its About page show: version.sh 1.4.0
# A release does this from its tag (.github/workflows/ipk.yml). webOS takes three numbers and nothing else.
set -e
echo "${1:-}" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+' || { echo "usage: version.sh <major.minor.patch> (got \"${1:-}\")" >&2; exit 1; }
cd "$(dirname "$0")/../../.."
sed -i "0,/^version = .*/s//version = \"$1\"/" crates/sonorad/Cargo.toml
sed -i "/^name = \"sonorad\"\$/{n;s/^version = .*/version = \"$1\"/}" Cargo.lock
echo "Mareea is $1"
