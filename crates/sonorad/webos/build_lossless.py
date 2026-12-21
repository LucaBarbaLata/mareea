# Builds the lossless add-on, which Mareea fetches when the listener asks for it (src/lossless.rs):
# build/mareea-lossless-<VERSION>.tar.gz, what Spotify's Soloist needs to run on the TV.
#   runtime/rt/     Ubuntu 24.04's armhf glibc and libraries, as the TV's own are soft-float and older
#   runtime/pa/     Ubuntu's PulseAudio 16.1, which Soloist plays into
#   runtime/shim/   libpulse.so.0 from tools/soloist/volshim.c, and Ubuntu's own renamed beside it
# Soloist itself is never in it: Spotify forbids passing it on, and sonorad fetches it from Spotify.
# Run from this folder: python3 build_lossless.py. The same runtime always gives the same bytes. Then
# publish the archive with SOURCES.md and the packages' licences on the branch `lossless`, and put its
# commit, size and SHA-256 in src/lossless.rs. A changed runtime needs a new VERSION there and here.
import gzip, hashlib, io, os, sys, tarfile

VERSION = 1
HERE = os.path.dirname(os.path.abspath(__file__))
RUNTIME = os.path.join(HERE, "runtime")
# the app carries these itself (app/soloist/pa/)
OWN = {"pa/daemon.conf", "pa/default.pa"}
SHIM = {"shim/libpulse.so.0", "shim/libpulse-real.so.0"}
EXECUTABLE = {"rt/ld-linux-armhf.so.3", "pa/pulseaudio", "pa/pacat", "pa/pactl"}

packages, known = [], set(SHIM)
for line in open(os.path.join(HERE, "lossless-sources.txt")):
    if not line.startswith("#") and line.strip():
        name, version, source, *files = line.split()
        packages.append((name, version, source))
        known.update(files)

files = {}
for folder, _, names in os.walk(RUNTIME):
    for name in names:
        path = os.path.join(folder, name)
        inside = os.path.relpath(path, RUNTIME).replace(os.sep, "/")
        if inside not in OWN:
            files[inside] = open(path, "rb").read()
if set(files) != known:
    sys.exit(f"runtime/ and lossless-sources.txt differ: {sorted(set(files) ^ known)}")

sources = "\n".join(f"| {n} | {v} | [{s}](https://launchpad.net/ubuntu/+source/{s}) |" for n, v, s in packages)
notes = f"""# Mareea's lossless add-on, version {VERSION}

What Spotify's Soloist needs to run on a soft-float LG TV. Mareea fetches it when lossless is switched on; nothing here
is Spotify's.

The files in `rt/` and `pa/` are unchanged from these Ubuntu 24.04 (noble) armhf packages, whose sources Ubuntu keeps under the
links. `shim/libpulse-real.so.0` is libpulse0's library with its soname changed, and `shim/libpulse.so.0` is built from
[volshim.c](https://github.com/LucaBarbaLata/mareea/blob/main/crates/sonorad/tools/soloist/volshim.c) (GPL-3.0-or-later). The
packages' licences are in `licenses/` on the branch this comes from.

| Package | Version | Source |
| --- | --- | --- |
{sources}
"""
files["SOURCES.md"] = notes.encode()
files["version"] = f"{VERSION}\n".encode()

raw = io.BytesIO()
with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as tar:
    for name in sorted(files):
        entry = tarfile.TarInfo(name)
        entry.size, entry.mode = len(files[name]), 0o755 if name in EXECUTABLE else 0o644
        tar.addfile(entry, io.BytesIO(files[name]))
packed = gzip.compress(raw.getvalue(), 9, mtime=0)

build = os.path.join(HERE, "build")
os.makedirs(build, exist_ok=True)
out = os.path.join(build, f"mareea-lossless-{VERSION}.tar.gz")
open(out, "wb").write(packed)
open(os.path.join(build, "SOURCES.md"), "w").write(notes)
print(out)
print("size", len(packed), "sha256", hashlib.sha256(packed).hexdigest(), "unpacked", sum(map(len, files.values())), "files", len(files))
