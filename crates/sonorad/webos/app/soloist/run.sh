#!/bin/sh
# Starts Spotify's Soloist (armhf, glibc 2.38+) on this soft-float webOS through its own runtime in
# rt/, playing into the private PulseAudio pa.sh starts (webOS's own drops Soloist's libpulse).
# bin/start.sh hands sonorad this script as SONORA_SOLOIST_LOADER, and the soloist crate calls it as
#   run.sh --library-path <rt> --argv0 <program> <program> --device-name "Sonora Soloist" ...
# Two of those change on the way: Soloist goes by the TV's name on the account's device list (the
# name sonorad has, $SONORAD_NAME), and shim/ comes first on its library path, so its libpulse is
# the shim that keeps its stream at full level (the TV's own volume is the one that moves; see
# tools/soloist/volshim.c). It runs from the Music Lite app's folder, wherever that is.
D=$(cd "${0%/*}" && pwd)
NAME=${SONORAD_NAME:-LG webOS TV (Music Lite)}
"$D/pa.sh" || exit 1
unset PULSE_COOKIE
export PULSE_SERVER=unix:/tmp/musiclite-pa/native
export PULSE_CLIENTCONFIG="$D/client.conf"
# Soloist asks PulseAudio for a 2 s buffer: libpulse holds it to this (lyrics sync, prompt controls)
export PULSE_LATENCY_MSEC=250

n=$#
prev=
for arg in "$@"; do
  new=$arg
  case $prev in
    --device-name) new=$NAME ;;
    --library-path) [ -f "$D/shim/libpulse.so.0" ] && new="$D/shim:$arg" ;;
  esac
  set -- "$@" "$new"
  prev=$arg
done
shift "$n"
exec "$D/rt/ld-linux-armhf.so.3" "$@"
