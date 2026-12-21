#!/bin/sh
# Runs sonorad's other commands from a shell on the TV, with Mareea's data and Soloist runtime:
#   sh /media/developer/apps/usr/palm/applications/com.lucariki.mareea/bin/cli.sh soloist pair
# (login, probe, soloist status|fetch|pair|on|off, artist <name>, lyrics). The Soloist PulseAudio a
# pairing starts is stopped again after, unless the app runs, so nothing is left running.
A=$(cd "${0%/*}/.." && pwd)
D=/media/developer/mareea
mkdir -p "$D" && chmod 700 "$D"
cd "$D" || exit 1
HOME="$D" SONORAD_NAME="${SONORAD_NAME:-LG webOS TV (Mareea)}" \
  SONORA_SOLOIST_LOADER="$A/soloist/run.sh" SONORA_SOLOIST_LIBRARIES="$D/lossless/rt" \
  "$A/bin/sonorad" "$@"
code=$?
[ -d /tmp/mareea.run ] || "$A/soloist/pa.sh" stop
exit "$code"
