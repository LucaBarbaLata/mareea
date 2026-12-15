#!/bin/sh
# Installs the Music Lite app on the TV: one IPK with sonorad, its UI and Soloist's runtime, which
# runs only while the app is open (bin/start.sh). The old Music app and its sonorad in
# /media/developer/sonorad are never touched; at the first install their Spotify sign-in, Soloist's
# key and the Soloist program are copied into Music Lite's data (/media/developer/musiclite).
# Build first (from ~/sonora):
#   cargo zigbuild --release -p sonorad --target armv7-unknown-linux-gnueabi.2.28
# Then: ./deploy.sh [tv-address|tv] [all|ui]
#   tv-address  default 192.168.0.16 ("tv" means the default too)
#   ui          swaps only the web UI inside the installed app
# The IPK goes in through Homebrew Channel, from a one-off HTTP server on the TV's loopback (node).
# If Music Lite is in front, it is relaunched so it starts the new build.
set -e
case "${1:-tv}" in
  tv) TV=192.168.0.16 ;;
  *) TV="$1" ;;
esac
MODE="${2:-all}"
HERE="$(cd "$(dirname "$0")" && pwd)"

[ -f "$HERE/ui/fonts/Inter-Regular.woff2" ] || { echo "ui/fonts is missing the WOFF2 subsets of Inter: see \"Fonts\" in CLAUDE.md"; exit 1; }
if [ "$MODE" = ui ]; then
  tar czf /tmp/musiclite-ui.tgz -C "$HERE" ui
  echo "copying the UI to $TV"
  scp -O -q /tmp/musiclite-ui.tgz "root@$TV:/tmp/"
  rm -f /tmp/musiclite-ui.tgz
  IPK=none
else
  IPK="$(cd "$HERE/webos" && python3 build_ipk.py | cut -d' ' -f1)"
  echo "copying $(basename "$IPK") to $TV"
  scp -O -q "$IPK" "root@$TV:/tmp/"
  IPK="$(basename "$IPK")"
fi

ssh "root@$TV" MODE="$MODE" IPK="$IPK" TV="$TV" 'sh -s' <<'REMOTE'
set -e
APP=com.lucariki.musiclite
A=/media/developer/apps/usr/palm/applications/$APP
D=/media/developer/musiclite
OLD=/media/developer/sonorad/.local/share
luna() { luna-send -n 1 "$@" </dev/null 2>/dev/null; }
FRONT=$(luna luna://com.webos.applicationManager/getForegroundAppInfo '{}' | sed -n 's/.*"appId": *"\([^"]*\)".*/\1/p')

if [ "$MODE" = ui ]; then
  [ -d "$A" ] || { echo "Music Lite is not installed yet: deploy it whole first"; exit 1; }
  rm -rf /tmp/musiclite-ui && mkdir /tmp/musiclite-ui && tar xzf /tmp/musiclite-ui.tgz -C /tmp/musiclite-ui
  rm -rf "$A/ui" && mv /tmp/musiclite-ui/ui "$A/ui" && rm -rf /tmp/musiclite-ui /tmp/musiclite-ui.tgz
  echo "Music Lite: UI swapped"
else
  # the first time: the old Music app's sign-in, but not its device ids, so the two are apart on
  # the account's device list; Soloist is paired again for Music Lite (bin/cli.sh soloist pair)
  NEW=$D/.local/share/sonora
  if [ ! -f "$NEW/accounts/spotify/credentials.json" ] && [ -f "$OLD/sonora/accounts/spotify/credentials.json" ]; then
    mkdir -p "$NEW/accounts/spotify/soloist"
    cp "$OLD/sonora/accounts/spotify/credentials.json" "$NEW/accounts/spotify/"
    [ -f "$OLD/sonora/accounts/spotify/soloist/key" ] && cp "$OLD/sonora/accounts/spotify/soloist/key" "$NEW/accounts/spotify/soloist/"
    [ -d "$OLD/sonora/soloist" ] && cp -r "$OLD/sonora/soloist" "$NEW/"
    chmod 700 "$D" && chmod -R go-rwx "$D/.local"
    echo "Music Lite: Spotify sign-in, Soloist's key and program copied from the Music app"
  fi

  # Homebrew Channel takes an http URL: a one-off server on the loopback hands it the file
  H=$(sha256sum "/tmp/$IPK" | cut -d' ' -f1)
  node -e '
    var fs = require("fs"), file = process.argv[1];
    var server = require("http").createServer(function (q, r) {
      r.writeHead(200, { "Content-Length": fs.statSync(file).size });
      fs.createReadStream(file).pipe(r);
    }).listen(0, "127.0.0.1", function () { console.log(server.address().port); });
    setTimeout(function () { process.exit(0); }, 180000);
  ' "/tmp/$IPK" >/tmp/musiclite-serve.port 2>&1 &
  SERVER=$!
  i=0
  while [ $i -lt 20 ] && ! grep -q '^[0-9]' /tmp/musiclite-serve.port; do sleep 1; i=$((i+1)); done
  PORT=$(head -1 /tmp/musiclite-serve.port)
  luna-send -w 170000 -i luna://org.webosbrew.hbchannel.service/install \
    "{\"ipkUrl\":\"http://127.0.0.1:$PORT/$IPK\",\"ipkHash\":\"$H\",\"subscribe\":true}" </dev/null >/tmp/musiclite-ipk.log 2>&1 &
  P=$!
  i=0
  while [ $i -lt 170 ] && ! grep -q -E '"finished": *true|"returnValue": *false' /tmp/musiclite-ipk.log; do sleep 1; i=$((i+1)); done
  kill $P $SERVER 2>/dev/null || true
  if grep -q '"finished": *true' /tmp/musiclite-ipk.log; then
    echo "Music Lite: $(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$A/appinfo.json") installed"
  else
    echo "Music Lite: install failed:"; cat /tmp/musiclite-ipk.log
  fi
  rm -f "/tmp/$IPK" /tmp/musiclite-ipk.log /tmp/musiclite-serve.port
  ls -d "$NEW/accounts/spotify/soloist/data/settings/Users/"*-user >/dev/null 2>&1 ||
    echo "Music Lite: Soloist is not paired yet, it plays through librespot until: sh $A/bin/cli.sh soloist pair"
fi

# a running app keeps its old sonorad and page until it is launched again: closed, sonorad ends
# by itself (the watcher's folder goes with it), and the launch starts the new one
if [ "$FRONT" = "$APP" ]; then
  luna luna://com.webos.applicationManager/closeByAppId "{\"id\":\"$APP\"}" >/dev/null || true
  i=0
  while [ -d /tmp/musiclite.run ] && [ $i -lt 20 ]; do sleep 1; i=$((i+1)); done
  luna luna://com.webos.applicationManager/launch "{\"id\":\"$APP\"}" >/dev/null || true
  echo "Music Lite: relaunched"
fi
[ -f "$D/token" ] && echo "from the laptop, while the app is open: http://$TV:8961/?token=$(cat "$D/token")"
true
REMOTE
echo done
