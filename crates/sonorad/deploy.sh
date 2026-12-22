#!/bin/sh
# Installs Mareea on the TV: one IPK with sonorad and its UI, which runs only while the app is open
# (bin/start.sh). Its data (Spotify's sign-in, Soloist, the settings) is in /media/developer/mareea and
# outlives a reinstall. No other app on the TV is touched.
# usage: deploy.sh [tv-address|tv] [all|ui|<file>.ipk]
#   tv-address  default $MAREEA_TV, or what the file .tv beside this script says ("tv" means the default too)
#   all         the default: packs and installs what was built here, from the repository's root, with
#               cargo zigbuild --release -p sonorad --target armv7-unknown-linux-gnueabi.2.28
#   ui          swaps only the web UI inside the installed app
#   <file>.ipk  installs that one, as downloaded from a release
# The IPK goes in through Homebrew Channel, from a one-off HTTP server on the TV's loopback (node).
# If Mareea is in front, it is relaunched so it starts the new build.
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
case "${1:-tv}" in
  tv) TV="${MAREEA_TV:-$(cat "$HERE/.tv" 2>/dev/null || true)}" ;;
  *) TV="$1" ;;
esac
[ -n "$TV" ] || { echo "which TV? deploy.sh <tv-address>, or MAREEA_TV, or its address in $HERE/.tv"; exit 1; }
MODE="${2:-all}"

[ -f "$HERE/ui/fonts/Inter-Regular.woff2" ] || { echo "ui/fonts is missing the WOFF2 subsets of Inter"; exit 1; }
if [ "$MODE" = ui ]; then
  python3 "$HERE/tools/join_ui.py"
  tar czf /tmp/mareea-ui.tgz -C "$HERE" ui
  echo "copying the UI to $TV"
  scp -O -q /tmp/mareea-ui.tgz "root@$TV:/tmp/"
  rm -f /tmp/mareea-ui.tgz
  IPK=none
else
  case "$MODE" in
    *.ipk) IPK="$MODE"; [ -f "$IPK" ] || { echo "there is no $IPK"; exit 1; } ;;
    *) IPK="$(cd "$HERE/webos" && python3 build_ipk.py | cut -d' ' -f1)" ;;
  esac
  echo "copying $(basename "$IPK") to $TV"
  scp -O -q "$IPK" "root@$TV:/tmp/"
  IPK="$(basename "$IPK")"
fi

[ "$MODE" = ui ] || MODE=all
ssh "root@$TV" MODE="$MODE" IPK="$IPK" TV="$TV" 'sh -s' <<'REMOTE'
set -e
APP=com.lucariki.mareea
A=/media/developer/apps/usr/palm/applications/$APP
D=/media/developer/mareea
luna() { luna-send -n 1 "$@" </dev/null 2>/dev/null; }
FRONT=$(luna luna://com.webos.applicationManager/getForegroundAppInfo '{}' | sed -n 's/.*"appId": *"\([^"]*\)".*/\1/p')

if [ "$MODE" = ui ]; then
  [ -d "$A" ] || { echo "Mareea is not installed yet: deploy it whole first"; exit 1; }
  rm -rf /tmp/mareea-ui && mkdir /tmp/mareea-ui && tar xzf /tmp/mareea-ui.tgz -C /tmp/mareea-ui
  rm -rf "$A/ui" && mv /tmp/mareea-ui/ui "$A/ui" && rm -rf /tmp/mareea-ui /tmp/mareea-ui.tgz
  echo "Mareea: UI swapped"
else
  # Homebrew Channel takes an http URL: a one-off server on the loopback hands it the file
  H=$(sha256sum "/tmp/$IPK" | cut -d' ' -f1)
  node -e '
    var fs = require("fs"), file = process.argv[1];
    var server = require("http").createServer(function (q, r) {
      r.writeHead(200, { "Content-Length": fs.statSync(file).size });
      fs.createReadStream(file).pipe(r);
    }).listen(0, "127.0.0.1", function () { console.log(server.address().port); });
    setTimeout(function () { process.exit(0); }, 180000);
  ' "/tmp/$IPK" >/tmp/mareea-serve.port 2>&1 &
  SERVER=$!
  i=0
  while [ $i -lt 20 ] && ! grep -q '^[0-9]' /tmp/mareea-serve.port; do sleep 1; i=$((i+1)); done
  PORT=$(head -1 /tmp/mareea-serve.port)
  luna-send -w 170000 -i luna://org.webosbrew.hbchannel.service/install \
    "{\"ipkUrl\":\"http://127.0.0.1:$PORT/$IPK\",\"ipkHash\":\"$H\",\"subscribe\":true}" </dev/null >/tmp/mareea-ipk.log 2>&1 &
  P=$!
  i=0
  while [ $i -lt 170 ] && ! grep -q -E '"finished": *true|"returnValue": *false' /tmp/mareea-ipk.log; do sleep 1; i=$((i+1)); done
  kill $P $SERVER 2>/dev/null || true
  if grep -q '"finished": *true' /tmp/mareea-ipk.log; then
    echo "Mareea: $(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$A/appinfo.json") installed"
  else
    echo "Mareea: install failed:"; cat /tmp/mareea-ipk.log
  fi
  rm -f "/tmp/$IPK" /tmp/mareea-ipk.log /tmp/mareea-serve.port
fi

# a running app keeps its old sonorad and page until it is launched again: closed, sonorad ends
# by itself (the watcher's folder goes with it), and the launch starts the new one
if [ "$FRONT" = "$APP" ]; then
  luna luna://com.webos.applicationManager/closeByAppId "{\"id\":\"$APP\"}" >/dev/null || true
  i=0
  while [ -d /tmp/mareea.run ] && [ $i -lt 20 ]; do sleep 1; i=$((i+1)); done
  luna luna://com.webos.applicationManager/launch "{\"id\":\"$APP\"}" >/dev/null || true
  echo "Mareea: relaunched"
fi
[ -f "$D/token" ] && echo "from the laptop, while the app is open: http://$TV:8961/?token=$(cat "$D/token")"
true
REMOTE
echo done
