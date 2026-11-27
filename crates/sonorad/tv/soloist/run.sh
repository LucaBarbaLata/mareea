#!/bin/sh
# Starts Spotify's Soloist (armhf, glibc 2.38+) on this soft-float webOS through its own runtime in
# rt/, playing into the private PulseAudio pa.sh starts (webOS's own drops Soloist's libpulse).
# sonorad is built with SONORA_SOLOIST_LOADER pointing here.
D=/media/developer/sonorad/soloist
"$D/pa.sh" || exit 1
unset PULSE_COOKIE
export PULSE_SERVER=unix:/tmp/sonorad-pa/native
export PULSE_CLIENTCONFIG="$D/client.conf"
# Soloist asks PulseAudio for a 2 s buffer: libpulse holds it to this (lyrics sync, prompt controls)
export PULSE_LATENCY_MSEC=250
exec "$D/rt/ld-linux-armhf.so.3" "$@"
