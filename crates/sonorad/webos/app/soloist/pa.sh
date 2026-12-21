#!/bin/sh
# Starts the private PulseAudio Soloist plays into, unless it runs already. webOS's PulseAudio 9 (an
# LG fork) drops every client that is not LG's own libpulse when it creates a stream, and Soloist's
# libpulse 16 is not LG's, so Soloist gets a stock PulseAudio 16.1 (Ubuntu 24.04 armhf, through the
# lossless add-on's rt/) whose only sink writes into a FIFO; LG's pacat (`sonorad pacat`) reads that
# into webOS's PulseAudio, the same way sonorad's own output gets there. Log: /tmp/mareea-pa.log
# `pa.sh stop` ends all of it: bin/start.sh does that once sonorad has ended, as nothing of the app
# is to outlive it. Its own folder and paths are apart from the old Music app's (/tmp/sonorad-pa),
# so the two never share a PulseAudio.
D=$(cd "${0%/*}" && pwd)
R=/tmp/mareea-pa
L=/tmp/mareea-pa.log
SONORAD=$(cd "$D/../bin" && pwd)/sonorad
RT=/media/developer/mareea/lossless

if [ "$1" = stop ]; then
  # the loop first, so it starts no pacat again; pacat could wait on the FIFO for good
  for what in reader pacat pa; do
    [ -f "$R/$what.pid" ] && kill "$(cat "$R/$what.pid")" 2>/dev/null
    rm -f "$R/$what.pid"
  done
  rm -f "$R/native" "$R/out"
  exit 0
fi

# waits up to 10 s for the socket, a tenth of a second at a time where sleep takes fractions
socket() {
  i=0
  while [ ! -S "$R/native" ] && [ $i -lt 100 ]; do
    sleep 0.1 2>/dev/null || { sleep 1; i=$((i+9)); }
    i=$((i+1))
  done
  [ -S "$R/native" ]
}

mkdir -p "$R" && chmod 700 "$R"
# running, or still starting: bin/start.sh starts it beside Spotify's sign-in, run.sh asks again later
if [ -f "$R/pa.pid" ] && kill -0 "$(cat "$R/pa.pid")" 2>/dev/null; then
  socket && exit 0
  echo "pa.sh: the private PulseAudio runs but has no socket, see $L" >&2
  exit 1
fi
[ -f "$L" ] && [ "$(wc -c <"$L")" -gt 262144 ] && : >"$L"
rm -f "$R/native" "$R/out"
mkfifo "$R/out"

# LD_BIND_NOW: otherwise pulseaudio execs /proc/self/exe again, which is the loader here
env -u PULSE_SERVER -u PULSE_COOKIE -u XDG_RUNTIME_DIR \
  LD_BIND_NOW=1 HOME="$R" PULSE_RUNTIME_PATH="$R" PULSE_STATE_PATH="$R/state" PULSE_CONFIG="$D/pa/daemon.conf" \
  nohup "$RT/rt/ld-linux-armhf.so.3" --library-path "$RT/rt:$RT/pa/modules" "$RT/pa/pulseaudio" \
    -n -F "$D/pa/default.pa" --dl-search-path="$RT/pa/modules" </dev/null >>"$L" 2>&1 &
PA=$!
echo "$PA" >"$R/pa.pid"

socket || { echo "pa.sh: the private PulseAudio did not start, see $L" >&2; exit 1; }

# the FIFO into webOS's PulseAudio, for as long as the private one runs (pacat again if it ends)
nohup sh -c "while kill -0 $PA 2>/dev/null; do
  $SONORAD pacat --raw --format=s16le --rate=44100 --channels=2 --latency-msec=150 --client-name=Soloist <$R/out &
  echo \$! >$R/pacat.pid
  wait \$!
  sleep 1
done" </dev/null >>"$L" 2>&1 &
echo "$!" >"$R/reader.pid"
exit 0
