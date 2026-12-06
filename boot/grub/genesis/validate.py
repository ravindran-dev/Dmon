#!/usr/bin/env python3
"""Check that a built Genesis theme has its boot-time images and fonts."""
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
theme = (root / "theme.txt").read_text()
for marker in ("+ boot_menu", 'id = "__timeout__"'):
    if marker not in theme:
        sys.exit(f"Missing theme component: {marker}")
for name in re.findall(r'"([^"]+\.(?:jpg|png))"', theme):
    for part in ("nw", "n", "ne", "w", "c", "e", "sw", "s", "se") if "*" in name else ("",):
        asset = root / name.replace("*", part)
        if not asset.is_file() or not asset.stat().st_size:
            sys.exit(f"Missing theme asset: {asset}")
for name in ("inter-menu.pf2", "inter-small.pf2"):
    with (root / name).open("rb") as font:
        if font.read(12) != b"FILE\x00\x00\x00\x04PFF2":
            sys.exit(f"Invalid GRUB font: {name}")
print(f"Validated Dmon Genesis assets in {root}")
