# Draws the Music Lite app's icons from ../ui/logo.svg: app/icon.png (80x80) and app/largeIcon.png
# (130x130), square to the edge as the TV's launcher crops them itself. Regenerate them with this
# script, never edit the PNGs: python3 render_icons.py (needs playwright and its headless Chromium,
# the venv tools/uitest.py uses).
import os
from playwright.sync_api import sync_playwright

HERE = os.path.dirname(os.path.abspath(__file__))
svg = open(os.path.join(HERE, "..", "ui", "logo.svg")).read().replace('rx="40"', 'rx="0"')

with sync_playwright() as p:
    browser = p.chromium.launch()
    for name, size in [("icon.png", 80), ("largeIcon.png", 130)]:
        page = browser.new_page(viewport={"width": size, "height": size})
        sized = svg.replace('width="168" height="168"', f'width="{size}" height="{size}"', 1)
        page.set_content('<style>html, body { margin: 0; overflow: hidden; background: #000; } svg { display: block; }</style>' + sized)
        page.screenshot(path=os.path.join(HERE, "app", name))
        print(name, size)
    browser.close()
