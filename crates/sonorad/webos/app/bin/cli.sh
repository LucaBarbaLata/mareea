#!/bin/sh
# Runs sonorad's other commands from a shell on the TV, with Music Lite's data and Soloist runtime:
#   sh /media/developer/apps/usr/palm/applications/com.lucariki.musiclite/bin/cli.sh soloist pair
# (login, probe, soloist status|fetch|pair|on|off, artist <name>, lyrics). The Soloist PulseAudio a
# pairing starts is stopped again after, unless the app runs, so nothing is left running.
A=$(cd "${0%/*}/.." && pwd)
D=/media/developer/musiclite
mkdir -p "$D" && chmod 700 "$D"
cd "$D" || exit 1
HOME="$D" SONORAD_NAME="${SONORAD_NAME:-LG webOS TV (Music Lite)}" \
  SONORA_SOLOIST_LOADER="$A/soloist/run.sh" SONORA_SOLOIST_LIBRARIES="$A/soloist/rt" \
  "$A/bin/sonorad" "$@"
code=$?
[ -d /tmp/musiclite.run ] || "$A/soloist/pa.sh" stop
exit "$code"
