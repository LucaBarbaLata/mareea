"""Drives Mareea's UI, served by sonorad on the TV in headless Chromium, read-only: every POST to
/api/ (play, pause, like...) is refused before it leaves the page, so nothing plays on the TV.

    pip install playwright && playwright install chromium-headless-shell
    export MAREEA_TV=<the TV's address>
    SONORAD_TOKEN=$(ssh root@$MAREEA_TV cat /media/developer/mareea/token) python uitest.py <screenshot dir>

SONORAD_URL names another sonorad than the TV's on :8961. Mareea has to be open, or its sonorad
started with bin/start.sh, which this page then keeps running. Needs a home feed with an artist card
and a playlist of 150 songs or more in the library: UITEST_PLAYLIST names it, else the first one."""
import json
import re
import sys
import time

from playwright.sync_api import sync_playwright

import os
URL = os.environ.get("SONORAD_URL") or "http://%s:8961/" % os.environ["MAREEA_TV"]
PLAYLIST = os.environ.get("UITEST_PLAYLIST")   # part of its name
BASE = URL + "?tv&token=" + os.environ.get("SONORAD_TOKEN", "")
OUT = sys.argv[1]
DELAY = 2.0  # seconds the list endpoints are held back, so the ghosts can be photographed

errors = []
requests = []

# list answers held back in the page while window.__hold is set, so the ghosts stay up a while
HOLD = """(function () {
  var f = window.fetch; window.__hold = 0;
  window.fetch = function (u, o) {
    var p = f.call(this, u, o), ms = window.__hold;
    if (!ms || !/\\/api\\/(artist|playlist|album|search)/.test(String(u))) return p;
    return p.then(function (r) { return new Promise(function (res) { setTimeout(function () { res(r); }, ms); }); });
  };
})();"""


with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1920, "height": 1080})
    page.on("pageerror", lambda e: errors.append("pageerror: " + str(e)))
    page.on("console", lambda m: m.type == "error" and errors.append("console: %s %s" % (m.text, m.location.get("url", "").split("?")[0])))
    page.on("request", lambda r: "/api/" in r.url and requests.append(r.url.split("/api/")[1]))
    page.add_init_script(HOLD)
    # the page's socket, to hand it a message as sonorad would send it
    page.add_init_script("(function () { var W = window.WebSocket; window.__ws = []; window.WebSocket = function (u) { var w = new W(u); window.__ws.push(w); return w; }; })();")
    # never touch playback on the TV: every command is refused before it leaves the page
    blocked = []
    page.route("**/api/**", lambda r: (blocked.append(r.request.url), r.abort()) if r.request.method == "POST" and "/api/perf" not in r.request.url else r.continue_())

    page.goto(BASE)
    page.wait_for_selector("#sections .section:not(.skeleton)", timeout=20000)
    page.wait_for_timeout(1500)
    page.screenshot(path=f"{OUT}/1-home.png")

    # prefetch: a card that keeps the focus asks for its list
    requests.clear()
    card = page.locator("#sections .card").nth(1)
    card.hover()
    page.wait_for_timeout(700)
    print("prefetch requests after hovering a card:", [r for r in requests if not r.startswith("perf")])

    # artist page: ghosts first, then the songs and albums
    page.evaluate("window.__hold = %d" % (DELAY * 1000))
    artist = page.locator("#sections .card.round-art").first
    for _ in range(20):      # rows are only built once near the screen
        if artist.count():
            break
        page.evaluate("document.getElementById('main').scrollBy(0, 700)")
        page.wait_for_timeout(200)
    print("artist card:", artist.locator(".title").inner_text())
    artist.scroll_into_view_if_needed()
    t0 = time.time()
    artist.click()
    page.wait_for_timeout(500)
    page.screenshot(path=f"{OUT}/2-artist-ghost.png")
    print("artist ghost rows:", page.locator("#d-list .trk.sk").count(), "ghost cards:", page.locator("#d-list .skeleton .card").count())
    page.wait_for_selector("#d-list .grid .card", timeout=30000)
    print("artist page drawn after %.2f s (with %.1f s held back)" % (time.time() - t0, DELAY))
    page.evaluate("window.__hold = 0")
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/3-artist.png")
    titles = page.locator("#d-list .results-title").all_inner_texts()
    rows = page.locator("#d-list .trk b").all_inner_texts()
    albums = page.locator("#d-list .grid .card .title").all_inner_texts()
    subs = page.locator("#d-list .grid .card .sub").all_inner_texts()
    print("artist sections:", titles, "| sub:", page.inner_text("#d-sub"))
    print("popular:", rows)
    print("albums:", list(zip(albums, subs))[:8], "...", len(albums))
    xs = page.evaluate("Array.prototype.map.call(document.querySelectorAll('#d-list .grid .card'), function (c) { return Math.round(c.getBoundingClientRect().left); })")
    print("album card columns:", sorted(set(xs)))
    page.evaluate("document.querySelector('#main').scrollTo(0, document.querySelector('#d-list .grid').offsetTop - 300)")
    page.wait_for_timeout(600)
    page.screenshot(path=f"{OUT}/4-artist-albums.png")

    # D-pad: from Play down through the songs into the albums
    page.mouse.move(1915, 1075)
    page.evaluate("document.getElementById('main').scrollTop = 0; document.getElementById('d-play').focus()")
    page.wait_for_timeout(300)
    trail = []
    for _ in range(6):
        page.keyboard.press("ArrowDown")
        page.wait_for_timeout(650)
        trail.append(page.evaluate("(document.activeElement.className.split(' ')[0]) + ':' + document.activeElement.innerText.split('\\n').slice(0, 2).join('/')"))
    print("down x6:", trail)
    page.keyboard.press("ArrowRight")
    page.wait_for_timeout(450)
    focused = page.evaluate("document.activeElement.className.split(' ')[0] + ':' + document.activeElement.innerText.split('\\n')[0]")
    print("then right:", focused)
    assert focused.startswith("card:"), "the D-pad did not reach the albums"

    # album from the artist page, then Back draws the artist page again with the focus kept
    page.keyboard.press("Enter")
    page.wait_for_selector("#d-kind:text('Album')", timeout=10000)
    page.wait_for_selector("#d-list .trk:not(.sk)", timeout=20000)
    print("album page:", page.inner_text("#d-title"), "|", page.inner_text("#d-sub"), "|", page.locator("#d-list .trk").count(), "rows")
    page.keyboard.press("Escape")
    page.wait_for_selector("#d-list .grid .card", timeout=20000)
    page.wait_for_timeout(300)
    print("Back: title", page.inner_text("#d-title"), "| focus on:", page.evaluate("document.activeElement.innerText.split('\\n')[0]"))
    page.keyboard.press("Escape")
    page.wait_for_timeout(500)
    print("Back again: view home?", page.evaluate("!document.getElementById('view-home').classList.contains('hidden')"))

    # search: ghosts, then results
    page.click(".tab[data-view=search]")
    page.evaluate("window.__hold = %d" % (DELAY * 1000))
    page.fill("#search-input", "linkin park")
    page.wait_for_timeout(900)
    page.screenshot(path=f"{OUT}/5-search-ghost.png")
    print("search ghost rows:", page.locator("#search-results .trk.sk").count(), "ghost sections:", page.locator("#search-results .skeleton").count())
    page.wait_for_selector("#search-results .trk:not(.sk)", timeout=30000)
    page.evaluate("window.__hold = 0")
    page.wait_for_timeout(800)
    page.screenshot(path=f"{OUT}/6-search.png")
    print("search results:", page.locator("#search-results .results-title").all_inner_texts())

    # a big playlist: ghosts, first rows at once, the rest of the first chunk after the frame
    page.click(".tab[data-view=library]")
    page.wait_for_selector("#library-grid .card:nth-child(3)", timeout=20000)
    page.evaluate("window.__hold = %d" % (DELAY * 1000))
    PLAYLIST = PLAYLIST or page.evaluate("""fetch('/api/playlists').then(function (r) { return r.json(); }).then(function (all) {
      return all.filter(function (p) { return p.track_count >= 150; })[0].name; })""")
    big = page.locator("#library-grid .card", has_text=PLAYLIST).first
    opened = big.evaluate("function (card) { return card.__item.id; }")
    big.click()
    page.wait_for_timeout(500)
    page.screenshot(path=f"{OUT}/7-playlist-ghost.png")
    print("playlist ghost rows:", page.locator("#d-list .trk.sk").count())
    page.wait_for_selector("#d-list .trk:not(.sk)", timeout=30000)
    first = page.locator("#d-list .trk").count()
    page.wait_for_timeout(400)
    print("playlist rows: first", first, "then", page.locator("#d-list .trk").count(), "| tail:", page.locator("#d-list .list-more").all_inner_texts(), "| sub:", page.inner_text("#d-sub"))
    page.evaluate("window.__hold = 0")
    page.screenshot(path=f"{OUT}/8-playlist.png")

    # sonorad says the list changed while its page is up: drawn again, scroll kept
    page.evaluate("document.getElementById('main').scrollTop = 900")
    page.wait_for_timeout(300)
    requests.clear()
    page.evaluate("""(function () {
      var ws = window.__ws[window.__ws.length - 1];
      var id = %s;
      ws.onmessage({ data: JSON.stringify({ list: 'playlist/' + id }) });
    })()""" % json.dumps(opened))
    page.wait_for_timeout(1500)
    print("list changed: asked again", [r for r in requests if r.startswith("playlist")], "| scroll", page.evaluate("document.getElementById('main').scrollTop"), "| rows", page.locator("#d-list .trk").count())

    # opened a second time within the minute: no request, drawn at once
    page.keyboard.press("Escape")
    page.wait_for_timeout(400)
    requests.clear()
    t0 = time.time()
    page.locator("#library-grid .card", has_text=PLAYLIST).first.click()
    page.wait_for_selector("#d-list .trk:not(.sk)", timeout=30000)
    print("again within a minute: %.0f ms, list requests: %s" % ((time.time() - t0) * 1000, [r for r in requests if r.startswith("playlist")]))

    print("errors:", errors or "none")
    print("playback commands refused:", blocked or "none")
    browser.close()
