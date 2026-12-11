#!/usr/bin/env python3
"""Write manifest.json (name, version, sha256, size) for a repository directory."""
import hashlib
import json
import subprocess
import sys
import time
from pathlib import Path

directory, channel, key = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
pkgs = []
for f in sorted(directory.glob("*.pkg.tar.zst")):
    info = subprocess.run(["bsdtar", "-xOf", str(f), ".PKGINFO"], capture_output=True, text=True).stdout
    meta = dict(line.split(" = ", 1) for line in info.splitlines() if " = " in line)
    pkgs.append({"name": meta.get("pkgname"), "version": meta.get("pkgver"), "file": f.name,
                 "size": f.stat().st_size, "sha256": hashlib.sha256(f.read_bytes()).hexdigest(),
                 "signature": (directory / (f.name + ".sig")).is_file()})
(directory / "manifest.json").write_text(json.dumps(
    {"repository": "dmon", "channel": channel, "signing_key": key,
     "generated": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "packages": pkgs}, indent=2) + "\n")
