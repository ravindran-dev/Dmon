#!/usr/bin/env python3
"""Minimal SwayFX window & workspace fade-in animations via Sway IPC.

SwayFX 0.6.1 has no built-in window/workspace slide animations, so this
event-driven daemon subscribes to `window` (new) and `workspace` (focus)
events and eases the target container's opacity (0.72 -> target) over ~110 ms.
Single-instance via flock.
"""
import fcntl
import json
import os
import subprocess
import sys
import threading
import time

RUN = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
LOCK_PATH = f"{RUN}/sway-animations.lock"

DURATION = 0.11
STEPS = 7
START_OPACITY = 0.72


def _target_opacity(con):
    app = (con.get("app_id") or "").lower()
    title = con.get("name") or ""
    if app == "firefox":
        return 0.82
    if app == "kitty" and title in ("btop", "Calendar"):
        return 0.94
    return 1.0


def _fade_con(con_id, target):
    for i in range(STEPS + 1):
        t = i / STEPS
        e = 1.0 - (1.0 - t) ** 3
        op = START_OPACITY + (target - START_OPACITY) * e
        subprocess.run(
            ["swaymsg", "-q", f"[con_id={con_id}] opacity {op:.3f}"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        if i < STEPS:
            time.sleep(DURATION / STEPS)


def _focused_in_workspace(ws):
    stack = [ws]
    while stack:
        n = stack.pop()
        if n.get("focused") and n.get("type") in ("con", "floating_con"):
            return n
        stack.extend(n.get("nodes", []) + n.get("floating_nodes", []))
    return None


def main():
    lock = open(LOCK_PATH, "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return 0

    while True:
        proc = subprocess.Popen(
            ["swaymsg", "-t", "subscribe", "-m", '["window","workspace"]'],
            stdout=subprocess.PIPE,
            text=True,
        )
        for line in proc.stdout:
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            change = ev.get("change")
            con = None
            if change == "new" and isinstance(ev.get("container"), dict):
                con = ev["container"]
            elif change == "focus" and isinstance(ev.get("current"), dict):
                con = _focused_in_workspace(ev["current"])
            if con and con.get("id"):
                threading.Thread(
                    target=_fade_con,
                    args=(con["id"], _target_opacity(con)),
                    daemon=True,
                ).start()
        time.sleep(1)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        pass
