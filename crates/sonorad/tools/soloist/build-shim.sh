#!/bin/sh
# Builds Soloist's libpulse shim (volshim.c) for the TV into <out>: libpulse.so.0 (the shim) and
# libpulse-real.so.0 (Ubuntu's libpulse renamed, which the shim loads). Copy both to
# crates/sonorad/webos/runtime/shim/, which the Music Lite IPK carries as soloist/shim/ (run.sh puts
# that folder first on Soloist's library path).
# usage: build-shim.sh <libpulse.so.0 of Ubuntu noble armhf libpulse0 1:16.1+dfsg1-2ubuntu10.1>
#                      <usr/include of libpulse-dev, same version> <out>
# needs zig (`python -m ziglang`, the venv of ~/webos-env.sh) and patchelf (`pip install patchelf`)
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$3"
cp "$1" "$3/libpulse-real.so.0"
chmod u+w "$3/libpulse-real.so.0"
patchelf --set-soname libpulse-real.so.0 "$3/libpulse-real.so.0"
python -m ziglang cc -target arm-linux-gnueabihf.2.31 -shared -fPIC -O2 -s -Wall -o "$3/libpulse.so.0" \
  -I "$2" "$HERE/volshim.c" -Wl,-soname,libpulse.so.0 "$3/libpulse-real.so.0"
