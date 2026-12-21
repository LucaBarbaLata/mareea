# Writes what Homebrew Channel reads to offer Mareea and its updates, for one released IPK:
#   apps.json                          the repository a listener adds in Homebrew Channel's settings, on the branch `repo`
#   com.lucariki.mareea.manifest.json  the same IPK's manifest alone, which goes with the release
#   icon.png, description.html         what the app's page there shows
# usage: python3 build_repo.py <the .ipk> <folder>
# The version is the IPK's own, and its address the one the release `v<version>` gives it.
import hashlib, json, os, re, shutil, sys

APP = "com.lucariki.mareea"
PROJECT = "https://github.com/LucaBarbaLata/mareea"
RAW = "https://raw.githubusercontent.com/LucaBarbaLata/mareea/repo"
HERE = os.path.dirname(os.path.abspath(__file__))

ipk, out = sys.argv[1:]
name = os.path.basename(ipk)
version = re.fullmatch(re.escape(APP) + r"_(\d+\.\d+\.\d+)_all\.ipk", name)
if not version:
    sys.exit(f"{name} is not named as build_ipk.py names an IPK")
version = version.group(1)
data = open(ipk, "rb").read()

manifest = {
    "id": APP,
    "version": version,
    "type": "web",
    "title": "Mareea",
    "appDescription": "Spotify made for the couch, on rooted LG TVs",
    "iconUri": f"{RAW}/icon.png",
    "sourceUrl": PROJECT,
    "rootRequired": True,
    "ipkUrl": f"{PROJECT}/releases/download/v{version}/{name}",
    "ipkHash": {"sha256": hashlib.sha256(data).hexdigest()},
    "ipkSize": len(data),
}
package = {
    "id": APP,
    "title": manifest["title"],
    "iconUri": manifest["iconUri"],
    "manifestUrl": f"{PROJECT}/releases/download/v{version}/{APP}.manifest.json",
    "manifest": manifest,
    "pool": "main",
    "category": "multimedia",
    "shortDescription": manifest["appDescription"],
    "fullDescriptionUrl": "description.html",
}
paging = {"page": 1, "count": 1, "maxPage": 1, "itemsTotal": 1, "prevUrl": None, "nextUrl": None}

os.makedirs(out, exist_ok=True)
for file, content in [("apps.json", {"paging": paging, "packages": [package]}), (f"{APP}.manifest.json", manifest)]:
    with open(os.path.join(out, file), "w") as f:
        json.dump(content, f, indent=2)
        f.write("\n")
shutil.copy(os.path.join(HERE, "app", "largeIcon.png"), os.path.join(out, "icon.png"))
shutil.copy(os.path.join(HERE, "repo", "description.html"), out)
print(f"Mareea {version} for Homebrew Channel is in {out}")
