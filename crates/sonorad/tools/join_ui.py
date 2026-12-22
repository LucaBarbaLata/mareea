"""Joins ui-src/*.js, in the order of their numbers, into ui/app.js, the one script the TV loads: join_ui.py [out]

One script loads faster on the TV than eighteen, and the parts share one scope, so any of them may call any other's
functions; what runs at once as the script loads sees only the parts before it. build_ipk.py, deploy.sh and
check_ui.sh join them by themselves; run it by hand after an edit when sonorad serves ui/ on a computer."""
import glob, os, sys

CRATE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
HEAD = """// Mareea: UI over sonorad. Chromium 79: no optional chaining, no nullish coalescing.
// Joined from ui-src/ by tools/join_ui.py: change the parts, not this.
(function () {
  'use strict';

"""


def joined():
    parts = sorted(glob.glob(os.path.join(CRATE, "ui-src", "*.js")))
    if not parts:
        sys.exit("ui-src/ holds no script")
    return HEAD + "\n".join(open(part, encoding="utf-8").read() for part in parts) + "})();\n"


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(CRATE, "ui", "app.js")
    # written beside and moved over, so a page loading just then never gets half of it
    with open(out + ".new", "w", encoding="utf-8", newline="\n") as file:
        file.write(joined())
    os.replace(out + ".new", out)
