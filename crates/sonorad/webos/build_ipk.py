# Builds tv/com.lucariki.music_<version>_all.ipk from app/. Run from this folder: python3 build_ipk.py
import io, json, os, tarfile, time, subprocess, sys
APP = "com.lucariki.music"; VER = "1.0.1"
src = "app"; out = os.path.join("..", "tv", f"{APP}_{VER}_all.ipk")
now = int(time.time())
def add_dir(t, name):
    ti = tarfile.TarInfo(name); ti.type = tarfile.DIRTYPE; ti.mode = 0o755; ti.mtime = now; ti.uname = ti.gname = "root"; t.addfile(ti)
def add_bytes(t, name, data, mode=0o644):
    ti = tarfile.TarInfo(name); ti.size = len(data); ti.mode = mode; ti.mtime = now; ti.uname = ti.gname = "root"; t.addfile(ti, io.BytesIO(data))
data = io.BytesIO(); size = 0
with tarfile.open(fileobj=data, mode="w:gz", format=tarfile.GNU_FORMAT) as t:
    for d in ["./", "./usr/", "./usr/palm/", "./usr/palm/applications/", f"./usr/palm/applications/{APP}/", "./usr/palm/packages/", f"./usr/palm/packages/{APP}/"]:
        add_dir(t, d)
    for f in sorted(os.listdir(src)):
        b = open(os.path.join(src, f), "rb").read(); size += len(b)
        add_bytes(t, f"./usr/palm/applications/{APP}/{f}", b)
    pkg = json.dumps({"app": APP, "id": APP, "loc_name": "Music", "package_format_version": 2, "vendor": "lucariki", "version": VER}, indent=2).encode()
    add_bytes(t, f"./usr/palm/packages/{APP}/packageinfo.json", pkg)
control = f"""Package: {APP}
Version: {VER}
Section: misc
Priority: optional
Architecture: all
Installed-Size: {max(1, size // 1024)}
Maintainer: lucariki <noreply@lucariki.top>
Description: Music for webOS, the TV UI for sonorad
webOS-Package-Format-Version: 2
webOS-Packager-Version: x.y.x
""".encode()
ctl = io.BytesIO()
with tarfile.open(fileobj=ctl, mode="w:gz", format=tarfile.GNU_FORMAT) as t:
    add_dir(t, "./"); add_bytes(t, "./control", control)
os.makedirs("build", exist_ok=True)
os.makedirs(os.path.dirname(out), exist_ok=True)
open("build/debian-binary", "wb").write(b"2.0\n")
open("build/control.tar.gz", "wb").write(ctl.getvalue())
open("build/data.tar.gz", "wb").write(data.getvalue())
if os.path.exists(out): os.remove(out)
# ar archive the way dpkg-deb and ares-package write it (member names without a trailing slash)
with open(out, "wb") as ar:
    ar.write(b"!<arch>\n")
    for name in ["debian-binary", "control.tar.gz", "data.tar.gz"]:
        body = open(os.path.join("build", name), "rb").read()
        header = f"{name:<16}{now:<12}{0:<6}{0:<6}{'100644':<8}{len(body):<10}`\n".encode()
        assert len(header) == 60
        ar.write(header)
        ar.write(body)
        if len(body) % 2:
            ar.write(b"\n")
print(out, os.path.getsize(out))
