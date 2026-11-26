#!/bin/sh
# Puts sonorad, its UI, its autostart and the Music app on the TV.
# Build first (from ~/sonora):
#   cargo zigbuild --release -p sonorad --target armv7-unknown-linux-gnueabi.2.28
# Then: ./deploy.sh [tv-address|tv] [all|ui]
#   tv-address  default 192.168.0.16 ("tv" means the default too)
#   ui          swaps only the web UI: sonorad keeps running, the music does not stop
# The Music app (IPK) is installed through Homebrew Channel only when its version changed
# (FORCE_IPK=1 installs it anyway); appInstallService/dev/install does nothing on this TV.
# If the Music app is in front, it is relaunched so it loads the new UI.
set -e
case "${1:-tv}" in
  tv) TV=192.168.0.16 ;;
  *) TV="$1" ;;
esac
MODE="${2:-all}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="$HERE/../../target/armv7-unknown-linux-gnueabi/release/sonorad"

[ -f "$HERE/ui/fonts/Inter-Regular.woff2" ] || { echo "ui/fonts is missing the WOFF2 subsets of Inter: see \"Fonts\" in CLAUDE.md"; exit 1; }
tar czf /tmp/sonorad-ui.tgz -C "$HERE" ui

if [ "$MODE" = ui ]; then
  echo "copying the UI to $TV"
  scp -O -q /tmp/sonorad-ui.tgz "root@$TV:/tmp/"
  FILES=""
  IPK=""
else
  [ -f "$BIN" ] || { echo "no binary at $BIN, build it first"; exit 1; }
  # rebuild the IPK when its sources are newer than the last one built
  IPK="$(ls "$HERE"/tv/com.lucariki.music_*_all.ipk 2>/dev/null | sort -V | tail -1)"
  if [ -z "$IPK" ] || [ -n "$(find "$HERE/webos/app" "$HERE/webos/build_ipk.py" -newer "$IPK" 2>/dev/null)" ]; then
    (cd "$HERE/webos" && python3 build_ipk.py >/dev/null)
    IPK="$(ls "$HERE"/tv/com.lucariki.music_*_all.ipk | sort -V | tail -1)"
  fi
  echo "copying to $TV"
  scp -O -q "$BIN" /tmp/sonorad-ui.tgz "$HERE/tv/61-sonorad" "$HERE/tv/asoundrc" "$IPK" "root@$TV:/tmp/"
fi
rm -f /tmp/sonorad-ui.tgz

ssh "root@$TV" MODE="$MODE" IPK="$(basename "${IPK:-none}")" FORCE_IPK="$FORCE_IPK" 'sh -s' <<'REMOTE'
set -e
D=/media/developer/sonorad
APP=com.lucariki.music
mkdir -p "$D"
luna() { luna-send -n 1 "$@" </dev/null 2>/dev/null; }
answering() {
  i=0
  while [ $i -lt 30 ]; do
    curl -fs http://127.0.0.1:8960/api/state >/dev/null 2>&1 && return 0
    sleep 1; i=$((i+1))
  done
  return 1
}
FRONT=$(luna luna://com.webos.applicationManager/getForegroundAppInfo '{}' | sed -n 's/.*"appId": *"\([^"]*\)".*/\1/p')

# UI
rm -rf "$D/ui.new" && mkdir "$D/ui.new" && tar xzf /tmp/sonorad-ui.tgz -C "$D/ui.new"
rm -rf "$D/ui" && mv "$D/ui.new/ui" "$D/ui" && rm -rf "$D/ui.new" /tmp/sonorad-ui.tgz

if [ "$MODE" != ui ]; then
  # binary: rename over the old one, which works even while it runs
  cp /tmp/sonorad "$D/sonorad.new" && chmod 755 "$D/sonorad.new" && mv -f "$D/sonorad.new" "$D/sonorad"
  rm -f /tmp/sonorad

  # audio route and autostart
  mv -f /tmp/asoundrc "$D/.asoundrc"
  cp /tmp/61-sonorad /var/lib/webosbrew/init.d/61-sonorad && chmod 755 /var/lib/webosbrew/init.d/61-sonorad
  rm -f /tmp/61-sonorad

  # (re)start: the autostart loop brings sonorad back by itself with the new binary
  if [ -f /tmp/sonorad-loop.pid ] && kill -0 "$(cat /tmp/sonorad-loop.pid)" 2>/dev/null; then
    killall sonorad 2>/dev/null || true
    echo "sonorad: restarting with the new build"
  else
    killall sonorad 2>/dev/null || true
    /var/lib/webosbrew/init.d/61-sonorad
    echo "sonorad: started"
  fi
  sleep 4
  if answering; then echo "sonorad: answering on :8960"; else echo "sonorad: not answering, see: tail -f /tmp/sonorad.log"; exit 1; fi

  # the Music app, through Homebrew Channel from a URL sonorad serves, when its version changed
  WANT=$(echo "$IPK" | sed -n 's/.*_\([0-9][0-9.]*\)_all\.ipk$/\1/p')
  HAVE=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "/media/developer/apps/usr/palm/applications/$APP/appinfo.json" 2>/dev/null)
  if [ "$WANT" != "$HAVE" ] || [ -n "$FORCE_IPK" ]; then
    mv -f "/tmp/$IPK" "$D/ui/music.ipk"
    H=$(sha256sum "$D/ui/music.ipk" | cut -d' ' -f1)
    luna-send -w 120000 -i luna://org.webosbrew.hbchannel.service/install \
      "{\"ipkUrl\":\"http://127.0.0.1:8960/music.ipk\",\"ipkHash\":\"$H\",\"subscribe\":true}" </dev/null >/tmp/music-ipk.log 2>&1 &
    P=$!
    i=0
    while [ $i -lt 120 ] && ! grep -q -E '"finished": *true|"returnValue": *false' /tmp/music-ipk.log; do sleep 1; i=$((i+1)); done
    kill $P 2>/dev/null || true
    if grep -q '"finished": *true' /tmp/music-ipk.log; then
      echo "Music: ${HAVE:-nothing} -> $WANT installed"
    else
      echo "Music: install failed:"; cat /tmp/music-ipk.log
    fi
    rm -f "$D/ui/music.ipk" /tmp/music-ipk.log
  else
    echo "Music: $HAVE already installed"
    rm -f "/tmp/$IPK"
  fi
fi

# a Music app in front keeps its old page until it is launched again
if [ "$FRONT" = "$APP" ]; then
  luna luna://com.webos.applicationManager/closeByAppId "{\"id\":\"$APP\"}" >/dev/null || true
  sleep 2
  luna luna://com.webos.applicationManager/launch "{\"id\":\"$APP\"}" >/dev/null || true
  echo "Music: relaunched with the new UI"
fi
REMOTE

echo "done. Open it from the TV's app list (Music), or from the laptop: http://$TV:8960/"
