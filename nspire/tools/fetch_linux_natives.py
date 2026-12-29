"""Builds a Linux-ready libraries folder for horizon-prepare in WSL.

The Windows launcher only downloads Windows natives. This mirrors the
launcher's libraries folder as symlinks and adds the Linux-only jars that
26.3.json lists, each checked against the SHA-1 in the version file.

    python3 -I fetch_linux_natives.py VERSION.json WIN_LIBRARIES OUT_LIBRARIES
"""
import hashlib
import json
import os
import sys
import urllib.request


def main():
    version, win_libs, out = sys.argv[1:4]
    v = json.load(open(version))
    for root, _dirs, files in os.walk(win_libs):
        rel = os.path.relpath(root, win_libs)
        os.makedirs(os.path.join(out, rel), exist_ok=True)
        for f in files:
            dst = os.path.join(out, rel, f)
            if not os.path.lexists(dst):
                os.symlink(os.path.join(root, f), dst)
    fetched = 0
    for lib in v["libraries"]:
        art = lib.get("downloads", {}).get("artifact")
        if not art:
            continue
        oses = [r.get("os", {}).get("name") for r in lib.get("rules", [])
                if r.get("action") == "allow" and "os" in r]
        if oses and "linux" not in oses:
            continue
        dst = os.path.join(out, art["path"])
        if os.path.exists(dst):
            continue
        if not art["url"].startswith("https://libraries.minecraft.net/"):
            sys.exit("unexpected host: " + art["url"])
        data = urllib.request.urlopen(art["url"]).read()
        if hashlib.sha1(data).hexdigest() != art["sha1"]:
            sys.exit("sha1 mismatch: " + art["url"])
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        with open(dst, "wb") as f:
            f.write(data)
        fetched += 1
        print("ok", len(data), art["path"])
    print("fetched", fetched)


main()
