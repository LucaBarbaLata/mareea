# The README's pictures, crates/sonorad/docs/*.jpg: python -I tools/readme_shots.py [out dir], in the
# playwright venv of uitest.py, with MAREEA_TV naming the TV and the old Music app's sonorad running there (:8960). The UI
# comes from this checkout, its data from that sonorad, read with GETs from here (Chromium keeps a
# page it was handed from the local network); every POST is answered here, so nothing reaches the TV
# and nothing plays there. The player shows a made-up song: own artwork, own words.
import json, mimetypes, os, subprocess, sys, time, urllib.request, urllib.error
from urllib.parse import urlparse
from playwright.sync_api import sync_playwright

UI = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "ui")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "docs")
HOST = os.environ["MAREEA_TV"]
TV = "http://%s:8960" % HOST
token = subprocess.check_output(["ssh", "-o", "BatchMode=yes", "root@" + HOST, "cat /media/developer/sonorad/token"]).decode().strip()

IDLE = {"state": "idle", "track": None, "position_ms": 0, "duration_ms": 0, "index": 0, "queue_len": 0, "volume": .12,
        "volume_step": .01, "shuffle": False, "repeat": "off", "liked": False, "next": None, "order": 0, "jam": None,
        "jam_link": None, "sleep": None, "seq": 1, "remote": None}
COVER = "data:image/svg+xml;charset=utf-8," + """<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 600 600'><defs><radialGradient id='a' cx='.3' cy='.25' r='.9'><stop offset='0' stop-color='%23ffb36b'/><stop offset='.45' stop-color='%23d9466f'/><stop offset='1' stop-color='%231c1240'/></radialGradient></defs><rect width='600' height='600' fill='url(%23a)'/><circle cx='420' cy='170' r='70' fill='%23fff3d6' opacity='.85'/><path d='M0 430 C120 380 220 470 330 420 C440 370 520 430 600 400 V600 H0Z' fill='%23120a2a' opacity='.85'/><path d='M0 480 C140 450 260 520 380 480 C480 450 540 490 600 470 V600 H0Z' fill='%23080512'/></svg>"""
TRACK = {"id": "demo", "name": "Lights Over Water", "artists": "Harbour Lanes", "album": "Night Ferries", "album_id": None,
         "cover": COVER, "duration_ms": 214000, "explicit": False}
PLAYING = dict(IDLE, state="playing", track=TRACK, position_ms=61500, duration_ms=214000, queue_len=12, liked=True, seq=2)
WORDS = ["Streetlights fold into the river", "Every window hums a tune", "We count the boats until the morning",
         "Slow and silver, like the moon", "Hold the line, the tide is turning", "Carry me where the harbour sleeps",
         "All the city lights are burning", "Soft as the promises we keep", "Lights over water", "Lights over water"]
LYRICS = {"id": "demo", "source": "Mareea", "credit": None, "writers": [], "synced": True, "again": False, "plain": None,
          "lines": [{"s": 40000 + i * 6000, "e": 40000 + (i + 1) * 6000, "t": t, "w": None, "bg": [], "counter": False} for i, t in enumerate(WORDS)]}

def handler(status, home_never=False):
    def handle(route):
        req = route.request
        path = urlparse(req.url).path
        if path.startswith("/api/"):
            if req.method != "GET":
                return route.fulfill(status=204)  # answered here: nothing reaches the TV
            if path == "/api/state":
                return route.fulfill(json=status)
            if path == "/api/lyrics":
                return route.fulfill(json=LYRICS)
            if path == "/api/queue":
                return route.fulfill(json=[])
            if home_never and path == "/api/home":
                return  # left unanswered: the splash stays
            # fetched here: Chromium keeps a page it was handed from reaching the local network
            ask = urllib.request.Request(TV + path + (("?" + urlparse(req.url).query) if urlparse(req.url).query else ""), headers={"Cookie": "sonorad=" + token})
            try:
                with urllib.request.urlopen(ask, timeout=60) as answer:
                    return route.fulfill(status=answer.status, body=answer.read(), content_type=answer.headers.get("Content-Type", "application/json"))
            except urllib.error.HTTPError as error:
                return route.fulfill(status=error.code, body=error.read())
        local = os.path.join(UI, path.lstrip("/") or "index.html")
        if not os.path.isfile(local):
            return route.fulfill(status=404)
        return route.fulfill(path=local, content_type=mimetypes.guess_type(local)[0] or "application/octet-stream")
    return handle

NO_SOCKET = "window.WebSocket = function () { return { send: function () {}, close: function () {} }; };"

with sync_playwright() as p:
    browser = p.chromium.launch()
    def page(status, query, home_never=False):
        ctx = browser.new_context(viewport={"width": 1920, "height": 1080})
        ctx.add_cookies([{"name": "sonorad", "value": token, "url": TV}])
        ctx.add_init_script(NO_SOCKET)
        pg = ctx.new_page()
        pg.route(TV + "/**", handler(status, home_never))
        pg.goto(TV + "/" + query)
        return pg
    def shot(pg, name):
        pg.screenshot(path=os.path.join(OUT, name), type="jpeg", quality=88)
        print("shot", name)

    # Home
    pg = page(IDLE, "?tv")
    pg.wait_for_selector("#sections .section .card", timeout=30000)
    time.sleep(6)
    shot(pg, "home.jpg")
    # an album's page, from the first album card on Home
    opened = pg.evaluate("""(function () { var cards = document.querySelectorAll('#sections .card');
        for (var i = 0; i < cards.length; i++) if (cards[i].__item && cards[i].__item.kind === 'album') { cards[i].click(); return cards[i].__item.name; } return null; })()""")
    print("album:", opened)
    if opened:
        pg.wait_for_selector(".view.active .trk, .trk", timeout=60000)
        time.sleep(3)
        shot(pg, "album.jpg")
    # Search with the genres
    pg.evaluate("document.querySelector('.tab[data-view=search]').click()")
    pg.wait_for_selector("#search-genres .genre, #search-genres > *", timeout=30000)
    time.sleep(5)
    shot(pg, "search.jpg")
    pg.context.close()

    # the full-screen player with the made-up song
    pg = page(PLAYING, "?tv&open=player")
    time.sleep(7)
    shot(pg, "player.jpg")
    pg.context.close()

    # the splash at the top of a breath
    pg = page(IDLE, f"?tv&app=1&boot={int(time.time() * 1000) - 2850}.0.0.0", home_never=True)
    pg.wait_for_selector("#splash.glow")
    pg.evaluate("document.getAnimations().forEach(function (a) { a.pause(); })")
    shot(pg, "splash.jpg")
    browser.close()
