#!/usr/bin/env bash
# Clipboard history picker for $mod+v. cliphist itself is already running
# (wl-paste --type text/image --watch cliphist store, started from sway/config)
# - this is just the picker UI on top of it.
set -euo pipefail

export LC_ALL=C

popup_match="wofi --conf.*clipboard-config"

if pgrep -u "$USER" -f "$popup_match" >/dev/null; then
  pkill -u "$USER" -f "$popup_match"
  exit 0
fi

THUMBS="${XDG_RUNTIME_DIR:-/tmp}/cliphist-thumbs"
mkdir -p "$THUMBS"

chosen="$(cliphist list | python3 -c '
import os, re, subprocess, sys

thumbs = sys.argv[1]
img_re = re.compile(r"^(\d+)\t\[\[ binary data .*?\b(png|jpe?g|webp|gif|bmp)\b.*\]\]$", re.I)
decoded = 0
for raw in sys.stdin:
    line = raw.rstrip("\n")
    m = img_re.match(line)
    if m:
        cid, ext = m.group(1), m.group(2).lower()
        path = os.path.join(thumbs, f"{cid}.{ext}")
        if not os.path.exists(path) and decoded < 20:
            try:
                data = subprocess.check_output(["cliphist", "decode"], input=line.encode())
                with open(path, "wb") as f:
                    f.write(data)
                decoded += 1
            except Exception:
                path = None
        if path and os.path.exists(path):
            print(f"img:{path}:text:{line}", flush=True)
            continue
    print(line, flush=True)
' "$THUMBS" | wofi --conf "$HOME/.config/wofi/clipboard-config" \
  --style "$HOME/.config/wofi/style.css" || true)"

[ -n "$chosen" ] || exit 0

chosen="${chosen#img:*:text:}"
printf '%s' "$chosen" | cliphist decode | wl-copy
notify-send -t 1500 "Clipboard" "Copied - press your paste key to insert it"
