#!/usr/bin/env python3
"""Log every window/workspace event while exam mode is on, so whatever stole
focus (and made Firefox leave fullscreen) can be named afterwards."""
import json
import subprocess
import sys
import time

log = open(sys.argv[1], "a", buffering=1)
log.write(f"--- exam mode on {time.strftime('%F %T')} ---\n")
p = subprocess.Popen(["swaymsg", "-t", "subscribe", "-m", '["window","workspace"]'],
                     stdout=subprocess.PIPE, text=True)
for line in p.stdout:
    try:
        e = json.loads(line)
    except ValueError:
        continue
    c = e.get("container") or e.get("current") or {}
    who = c.get("app_id") or (c.get("window_properties") or {}).get("class") or c.get("name")
    log.write(f"{time.strftime('%T')} {str(e.get('change')):<11} {str(who):<28} "
              f"fullscreen={c.get('fullscreen_mode')} {str(c.get('name'))[:60]!r}\n")
