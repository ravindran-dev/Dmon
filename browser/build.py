#!/usr/bin/env python3
"""Pack newtab/ into dmon-newtab.xpi. usage: build.py [out.xpi]"""
import sys
import zipfile
from pathlib import Path

here = Path(__file__).resolve().parent / "newtab"
out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent / "dmon-newtab.xpi"
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for f in sorted(here.iterdir()):
        z.write(f, f.name)
print(out)
