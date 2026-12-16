# Draws the splash's two glows as pictures: ../ui/splash-halo.png (the light around the icon) and
# ../ui/splash-shine.png (the light on the name), which splash.css stretches back to their size. As
# box-shadow and text-shadow the TV's GPU blurred them anew at every launch (up to 130 px, at full size),
# and that alone made the way in drop frames (Luca, 2026-12-16: "the boot animation is laggy until it
# reaches the glow"); a blur is smooth, so a quarter (the halo) or half (the shine) of the pixels loses
# nothing once stretched. The shadows' sizes and colours live here, not in splash.css. Regenerate with
# this script, never edit the PNGs: python3 render_glows.py (needs playwright and its headless Chromium,
# the venv tools/uitest.py uses).
import base64
import os
from playwright.sync_api import sync_playwright

HERE = os.path.dirname(os.path.abspath(__file__))
UI = os.path.join(HERE, "..", "ui")

# box-shadow around the 168 px icon (radius 40): blur, spread, colour
HALO = [(40, 6, "rgba(229, 54, 111, .55)"), (90, 18, "rgba(255, 122, 89, .28)"), (130, 30, "rgba(110, 59, 219, .24)")]
# text-shadow on the name: blur, colour
SHINE = [(18, "rgba(255, 196, 220, .8)"), (44, "rgba(232, 46, 122, .55)"), (88, "rgba(124, 70, 214, .35)")]
# room around the icon and the name for the widest shadow (spread + 1.5 × blur, as far as Chromium draws
# one), a multiple of 4 and 2 so the pictures are whole pixels; splash.css places them by these
HALO_PAD, HALO_SCALE = 228, 0.25
SHINE_PAD, SHINE_SCALE = 132, 0.5
# the icon is drawn this far away and its shadows brought back: a box-shadow leaves a hole under its own
# box, which stretched would show as a dark rim around the icon, and the icon covers the light anyway
AWAY = 10000


def font(face):
    with open(os.path.join(UI, "fonts", f"Inter-{face}.woff2"), "rb") as f:
        return "data:font/woff2;base64," + base64.b64encode(f.read()).decode()


page_html = f"""<style>
@font-face {{ font-family: Inter; src: url({font('Bold')}) format('woff2'); font-weight: 700; }}
@font-face {{ font-family: Inter; src: url({font('Medium')}) format('woff2'); font-weight: 500; }}
html, body {{ margin: 0; background: transparent; -webkit-font-smoothing: antialiased; }}
#halo {{ display: inline-block; zoom: {HALO_SCALE}; padding: {HALO_PAD}px; }}
#halo i {{ display: block; width: 168px; height: 168px; border-radius: 40px; position: relative; left: -{AWAY}px;
  box-shadow: {', '.join(f'{AWAY}px 0 {b}px {s}px {c}' for b, s, c in HALO)}; }}
#shine {{ display: inline-block; zoom: {SHINE_SCALE}; padding: {SHINE_PAD}px; white-space: nowrap; color: transparent;
  font-family: Inter; font-size: 104px; font-weight: 700; letter-spacing: -.03em; line-height: 1.1;
  text-shadow: {', '.join(f'0 0 {b}px {c}' for b, c in SHINE)}; }}
#shine b {{ font-weight: 500; }}
</style>
<div id="halo"><i></i></div><br><div id="shine">Music <b>Lite</b></div>"""

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1200, "height": 800})
    page.set_content(page_html)
    page.evaluate("document.fonts.ready")
    for name in ("halo", "shine"):
        out = os.path.join(UI, f"splash-{name}.png")
        page.locator(f"#{name}").screenshot(path=out, omit_background=True)
        box = page.locator(f"#{name}").bounding_box()
        print(f"splash-{name}.png", round(box["width"]), "x", round(box["height"]), os.path.getsize(out), "bytes")
    browser.close()
