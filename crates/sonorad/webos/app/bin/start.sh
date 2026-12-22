#!/bin/sh
# Starts Mareea's sonorad for the app that is opening, unless it runs already, and returns at
# once: the app runs it as root through Homebrew Channel's exec, which waits for it to end.
#   sh /media/developer/apps/usr/palm/applications/com.lucariki.mareea/bin/start.sh
# It prints `key:<this run's secret>`, which the page then brings with all it asks (src/guard.rs): Homebrew
# Channel hands what is printed to that page alone. Root reads it in /tmp/mareea.run/secret.
# Nothing of the app runs while it is closed. sonorad stops the music and ends with 0 once the app
# leaves the screen (or no page of it stays connected); the watcher started here then stops
# Soloist's PulseAudio, whatever is left of Soloist, and itself. sonorad ending any other way (the
# engine or Spotify Connect stopped, a crash) is started again, three times in a row at most.
# Its data (Spotify's sign-in, Soloist, the settings, the cache) is in /media/developer/mareea,
# which outlives a reinstall. Logs: /tmp/mareea.log, /tmp/mareea-pa.log. A file named debug
# there has sonorad and soloist log at debug level.
A=$(cd "${0%/*}/.." && pwd)
D=/media/developer/mareea
RUN=/tmp/mareea.run
L=/tmp/mareea.log
NAME=${SONORAD_NAME:-LG webOS TV (Mareea)}

# one that is on its way out (the app was left a moment ago and is opened again) would answer and then be
# gone: its end takes about 2 s and is waited for, 10 s at most
waited=0
while [ -f "$RUN/ending" ] && [ "$waited" -lt 50 ]; do
  usleep 200000
  waited=$((waited + 1))
done

# one watcher at a time; a folder is made or not in one step, where a pid file is not
if ! mkdir "$RUN" 2>/dev/null; then
  pid=$(cat "$RUN/pid" 2>/dev/null)
  [ -z "$pid" ] && sleep 1 && pid=$(cat "$RUN/pid" 2>/dev/null)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    echo "key:$(cat "$RUN/secret" 2>/dev/null)"
    exit 0
  fi
  # left by a watcher that was killed
  rm -rf "$RUN"
  mkdir "$RUN" 2>/dev/null || exit 0
fi
(umask 077 && head -c 32 /dev/urandom | sha256sum | cut -c1-48 >"$RUN/secret")

# an install may not keep the modes
chmod 755 "$A/bin/sonorad" "$A/soloist/run.sh" "$A/soloist/pa.sh" 2>/dev/null
mkdir -p "$D" && chmod 700 "$D"
cp "$A/asoundrc" "$D/.asoundrc"
# the Spotify credentials only for root: librespot warns when anyone else could read them
[ -d "$D/.local" ] && chmod -R go-rwx "$D/.local" 2>/dev/null
# the lossless add-on's PulseAudio starts beside Spotify's sign-in rather than after it, when Soloist is paired
# and switched on (soloist/src/lib.rs: settings/Users/*-user, no "off"); run.sh then finds it up
S=$D/.local/share/sonora/accounts/spotify/soloist
if [ -f "$D/lossless/version" ] && [ ! -f "$D/lossless.remove" ] && [ ! -f "$S/off" ] &&
  ls -d "$S/data/settings/Users/"*-user >/dev/null 2>&1; then
  setsid "$A/soloist/pa.sh" </dev/null >/dev/null 2>&1 &
fi

# a session of its own: nothing that ends Homebrew Channel's service takes it along
setsid nohup sh -c '
  A=$1 D=$2 L=$3 RUN=$4 NAME=$5
  cd "$D" || exit 1
  unset PULSE_SERVER PULSE_RUNTIME_PATH XDG_RUNTIME_DIR
  LOG="info,symphonia_format_ogg=warn,symphonia_core=warn"
  [ -f "$D/debug" ] && LOG="$LOG,soloist=debug,sonorad=debug"
  tries=0
  while true; do
    [ -f "$L" ] && [ "$(wc -c <"$L")" -gt 1048576 ] && : >"$L"
    began=$(date +%s)
    # from its file, never an argument: any app may list the arguments of a process
    SONORAD_SECRET=$(cat "$RUN/secret") HOME="$D" SONORA_KEEP_STREAM=1 SONORAD_BIND=0.0.0.0:8961 SONORAD_UI="$A/ui" SONORAD_NAME="$NAME" \
      SONORA_SOLOIST_LOADER="$A/soloist/run.sh" SONORA_SOLOIST_LIBRARIES="$D/lossless/rt" RUST_LOG="$LOG" \
      "$A/bin/sonorad" serve >>"$L" 2>&1
    code=$?
    [ "$code" = 0 ] && break
    # sonorad asked for it: the lossless add-on was set up or is to go, which only a start looks at
    if [ "$code" = 3 ]; then
      "$A/soloist/pa.sh" stop
      echo "start.sh: starting sonorad over, as it asked" >>"$L"
      continue
    fi
    [ $(($(date +%s) - began)) -gt 120 ] && tries=0
    tries=$((tries + 1))
    if [ "$tries" -ge 3 ]; then
      echo "start.sh: sonorad ended with $code three times in a row, giving up" >>"$L"
      break
    fi
    echo "start.sh: sonorad ended with $code, starting it again" >>"$L"
    sleep 2
  done
  "$A/soloist/pa.sh" stop
  # Soloist ends with sonorad (the soloist crate ties it to it); this is for one that did not
  pkill -f "$D/lossless/rt/ld-linux-armhf.so.3" 2>/dev/null
  echo "start.sh: ended" >>"$L"
  rm -rf "$RUN"
' start.sh "$A" "$D" "$L" "$RUN" "$NAME" </dev/null >/dev/null 2>&1 &
echo "$!" >"$RUN/pid"
echo "key:$(cat "$RUN/secret")"
exit 0
