#!/bin/sh
# Makes ~/webos-sysroot, what sonorad is linked against for the TV: an ALSA library with the TV's soft-float ABI, from
# Debian 10, which has the TV's glibc (2.28). It is only linked against; on the TV sonorad loads the TV's own.
# usage: sysroot.sh [folder]   (default ~/webos-sysroot, where webos-env.sh looks)
set -e
ROOT=${1:-$HOME/webos-sysroot}
URL=https://archive.debian.org/debian/pool/main/a/alsa-lib/libasound2_1.1.8-1_armel.deb
SHA=75a97d4fe2eed55dd35798ff10c64b40b3e85682eb8004c09cf3edfceed3fb5d
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
curl -fsSL --retry 5 --retry-all-errors -o "$TMP/alsa.deb" "$URL"
echo "$SHA  $TMP/alsa.deb" | sha256sum -c - >/dev/null
dpkg-deb -x "$TMP/alsa.deb" "$TMP/x"
mkdir -p "$ROOT/usr/lib/pkgconfig"
cp -L "$TMP/x/usr/lib/arm-linux-gnueabi/libasound.so.2" "$ROOT/usr/lib/libasound.so.2"
ln -sf libasound.so.2 "$ROOT/usr/lib/libasound.so"
cat >"$ROOT/usr/lib/pkgconfig/alsa.pc" <<'PC'
prefix=/usr
libdir=${prefix}/lib
includedir=${prefix}/include
Name: alsa
Description: ALSA, to link against for the TV
Version: 1.1.8
Libs: -L${libdir} -lasound
Cflags: -I${includedir}
PC
echo "$ROOT is ready"
