#!/bin/sh
# Stops playback and puts the TV back to 0 if its volume is ever above 0, for N seconds (default 240).
# Run it on the TV, detached, before ANY playback test there: setsid /tmp/volguard.sh 600 </dev/null >/dev/null 2>&1 &
# (2026-11-27: a test took the TV to 100 while music played)
# It pauses Mareea's sonorad (:8961), the one this repository builds; the old Music app's is on :8960.
end=$(( $(date +%s) + ${1:-240} ))
# the secret of the run that plays, which changes with every launch (bin/start.sh)
key() { cat /tmp/mareea.run/secret 2>/dev/null; }
while [ $(date +%s) -lt $end ]; do
  v=$(luna-send -n 1 -f luna://com.webos.service.audio/master/getVolume "{}" </dev/null 2>/dev/null | sed -n "s/.*\"volume\": *\([0-9]*\).*/\1/p" | head -1)
  if [ -n "$v" ] && [ "$v" -gt 0 ]; then
    # while another device plays, a pause would go to it, and no sound of it comes from here
    curl -s -m 2 "http://127.0.0.1:8961/api/state?key=$(key)" | grep -q '"remote":{' ||
      curl -s -m 2 -X POST "http://127.0.0.1:8961/api/pause?key=$(key)" >/dev/null
    luna-send -n 1 luna://com.webos.service.audio/master/setVolume "{\"soundOutput\":\"tv_external_speaker\",\"volume\":0}" </dev/null >/dev/null 2>&1
    echo "volguard: TV volume was $v at $(date +%T), paused and set to 0" >> /tmp/volguard.log
  fi
  sleep 1
done
