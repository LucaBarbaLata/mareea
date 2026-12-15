# Builds build/com.lucariki.musiclite_<version>_all.ipk: the whole Music Lite app, which carries
# sonorad and starts it itself (bin/start.sh), so nothing of it runs while the app is closed.
# Run from this folder after building sonorad for the TV: python3 build_ipk.py
#   app/       appinfo.json (main: ui/index.html), the icons, bin/start.sh, the ALSA route and Soloist's
#              scripts and configs
#   ../ui/     the page sonorad serves, as ui/
#   runtime/   Soloist's runtime (rt/, pa/, shim/), not in git: copy it from a TV that has it
#              (/media/developer/sonorad/soloist) or build it with tools/soloist
#   the binary from ../../../target/armv7-unknown-linux-gnueabi/release/sonorad
# The version is sonorad's own (Cargo.toml). The Soloist program itself is never in it: Spotify
# forbids passing it on, so sonorad fetches it for the listener into its data folder.
import io, json, os, re, tarfile, time, sys

APP = "com.lucariki.musiclite"
TITLE = "Music Lite"
HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.dirname(HERE)
BINARY = os.path.join(CRATE, "..", "..", "target", "armv7-unknown-linux-gnueabi", "release", "sonorad")
RUNTIME = os.path.join(HERE, "runtime")
# what has to be able to run; everything else goes in at 0644
EXECUTABLE = {"bin/sonorad", "bin/start.sh", "bin/cli.sh", "soloist/run.sh", "soloist/pa.sh",
              "soloist/rt/ld-linux-armhf.so.3", "soloist/pa/pulseaudio", "soloist/pa/pacat", "soloist/pa/pactl"}
# the copies on the TV that the scripts and configs in app/soloist/ replace
SUPERSEDED = {"pa/daemon.conf", "pa/default.pa"}

version = re.search(r'^version\s*=\s*"([^"]+)"', open(os.path.join(CRATE, "Cargo.toml")).read(), re.M).group(1)
for need, what in [(BINARY, "sonorad for the TV: cargo zigbuild --release -p sonorad --target armv7-unknown-linux-gnueabi.2.28"),
                   (os.path.join(RUNTIME, "rt", "ld-linux-armhf.so.3"), "Soloist's runtime in webos/runtime/ (see the top of this file)")]:
    if not os.path.exists(need):
        sys.exit(f"missing {need}: {what}")

now = int(time.time())
root = f"./usr/palm/applications/{APP}/"
size = 0

def info(name, mode, length=0, kind=tarfile.REGTYPE):
    ti = tarfile.TarInfo(name)
    ti.type, ti.mode, ti.size, ti.mtime = kind, mode, length, now
    ti.uname = ti.gname = "root"
    return ti

def add_dir(t, name):
    t.addfile(info(name, 0o755, kind=tarfile.DIRTYPE))

def add_bytes(t, name, data, mode=0o644):
    global size
    size += len(data)
    t.addfile(info(name, mode, len(data)), io.BytesIO(data))

def add_tree(t, src, dest, made, skip=()):
    """Adds every file under `src` as `dest/...` inside the app, with the folders on the way."""
    for folder, dirs, files in os.walk(src):
        dirs.sort()
        rel = os.path.relpath(folder, src)
        for f in sorted(files):
            inside = os.path.normpath(os.path.join(dest, rel, f)).replace(os.sep, "/")
            if os.path.normpath(os.path.join(rel, f)).replace(os.sep, "/") in skip:
                continue
            parts = inside.split("/")[:-1]
            for i in range(1, len(parts) + 1):
                d = "/".join(parts[:i])
                if d and d not in made:
                    made.add(d)
                    add_dir(t, root + d + "/")
            data = open(os.path.join(folder, f), "rb").read()
            if inside == "appinfo.json":
                manifest = json.loads(data)
                manifest["version"] = version
                data = (json.dumps(manifest, indent=2) + "\n").encode()
            add_bytes(t, root + inside, data, 0o755 if inside in EXECUTABLE else 0o644)

data = io.BytesIO()
with tarfile.open(fileobj=data, mode="w:gz", format=tarfile.GNU_FORMAT) as t:
    for d in ["./", "./usr/", "./usr/palm/", "./usr/palm/applications/", root, "./usr/palm/packages/", f"./usr/palm/packages/{APP}/"]:
        add_dir(t, d)
    made = set()
    add_tree(t, os.path.join(HERE, "app"), ".", made)
    add_tree(t, os.path.join(CRATE, "ui"), "ui", made)
    add_tree(t, RUNTIME, "soloist", made, skip=SUPERSEDED)
    add_bytes(t, root + "bin/sonorad", open(BINARY, "rb").read(), 0o755)
    pkg = json.dumps({"app": APP, "id": APP, "loc_name": TITLE, "package_format_version": 2, "vendor": "lucariki", "version": version}, indent=2).encode()
    add_bytes(t, f"./usr/palm/packages/{APP}/packageinfo.json", pkg)

control = f"""Package: {APP}
Version: {version}
Section: misc
Priority: optional
Architecture: all
Installed-Size: {max(1, size // 1024)}
Maintainer: lucariki <noreply@lucariki.top>
Description: Music Lite for webOS, Spotify through sonorad, which runs only while the app is open
webOS-Package-Format-Version: 2
webOS-Packager-Version: x.y.x
""".encode()
ctl = io.BytesIO()
with tarfile.open(fileobj=ctl, mode="w:gz", format=tarfile.GNU_FORMAT) as t:
    add_dir(t, "./"); add_bytes(t, "./control", control)

build = os.path.join(HERE, "build")
os.makedirs(build, exist_ok=True)
out = os.path.join(build, f"{APP}_{version}_all.ipk")
members = [("debian-binary", b"2.0\n"), ("control.tar.gz", ctl.getvalue()), ("data.tar.gz", data.getvalue())]
# ar archive the way dpkg-deb and ares-package write it (member names without a trailing slash)
with open(out, "wb") as ar:
    ar.write(b"!<arch>\n")
    for name, body in members:
        header = f"{name:<16}{now:<12}{0:<6}{0:<6}{'100644':<8}{len(body):<10}`\n".encode()
        assert len(header) == 60
        ar.write(header)
        ar.write(body)
        if len(body) % 2:
            ar.write(b"\n")
print(out, os.path.getsize(out))
