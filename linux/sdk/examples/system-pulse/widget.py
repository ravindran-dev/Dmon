#!/usr/bin/env python3
"""System Pulse - a Dmon Panel (Waybar) widget.

Prints one Waybar JSON object per run: {"text", "tooltip", "class"}.
Data comes from Dmon Core over IPC; without Core it still prints a line.
"""
import json
import os
import sys

for lib in ("/usr/share/dmon/lib", os.path.expanduser("~/.local/share/dmon/lib")):
    if os.path.isfile(os.path.join(lib, "dmon_ipc.py")):
        sys.path.insert(0, lib)
try:
    import dmon_ipc
except ImportError:                      # running outside a Dmon system
    dmon_ipc = None


def render(status: dict) -> dict:
    bats = status.get("batteries") or []
    if bats:
        b = bats[0]
        return {"text": f"{b['capacity']}%", "tooltip": f"{b['name']}: {b['status']}",
                "class": "low" if b["capacity"] <= 15 else "ok"}
    load = status.get("load", [0])[0]
    return {"text": f"load {load:.2f}", "tooltip": f"{status.get('hostname', '')}", "class": "ok"}


def main() -> int:
    status = {}
    if dmon_ipc:
        try:
            with dmon_ipc.Client(timeout=2) as c:
                status = c.call("system.status")
        except dmon_ipc.IPCError as e:
            print(json.dumps({"text": "–", "tooltip": e.message, "class": "error"}))
            return 0
    print(json.dumps(render(status)), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
