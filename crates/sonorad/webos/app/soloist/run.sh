#!/bin/sh
# Starts Spotify's Soloist (armhf, glibc 2.38+) on this soft-float webOS through its own runtime, the
# lossless add-on sonorad fetches into the data folder (rt/, pa/ and shim/; src/lossless.rs), playing into the private PulseAudio pa.sh starts (webOS's own drops Soloist's libpulse).
# bin/start.sh hands sonorad this script as SONORA_SOLOIST_LOADER, and the soloist crate calls it as
#   run.sh --library-path <rt> --argv0 <program> <program> --device-name "Sonora Soloist" ...
# Two of those change on the way: Soloist goes by the TV's name on the account's device list (the
# name sonorad has, $SONORAD_NAME), and shim/ comes first on its library path, so its libpulse is
# the shim that keeps its stream at full level (the TV's own volume is the one that moves; see
# tools/soloist/volshim.c). It runs from Mareea's folder, wherever that is.
D=$(cd "${0%/*}" && pwd)
R=/media/developer/mareea/lossless
NAME=${SONORAD_NAME:-LG webOS TV (Mareea)}
"$D/pa.sh" || exit 1
unset PULSE_COOKIE
export PULSE_SERVER=unix:/tmp/mareea-pa/native
export PULSE_CLIENTCONFIG="$D/client.conf"
# Soloist asks PulseAudio for a 2 s buffer: libpulse holds it to this (lyrics sync, prompt controls)
export PULSE_LATENCY_MSEC=250

n=$#
prev=
for arg in "$@"; do
  new=$arg
  case $prev in
    --device-name) new=$NAME ;;
    --library-path) [ -f "$R/shim/libpulse.so.0" ] && new="$R/shim:$arg" ;;
  esac
  set -- "$@" "$new"
  prev=$arg
done
shift "$n"
exec "$R/rt/ld-linux-armhf.so.3" "$@"
