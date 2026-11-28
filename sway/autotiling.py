#!/usr/bin/env python3
"""Hyprland-style "dwindle" tiling for sway.

Sway splits every new window side by side, so windows only ever stack
horizontally. This watches focus changes and sets the NEXT split along the
focused window's longer side: a wide window splits left|right, a tall one
top/bottom - the alternating spiral Hyprland's dwindle layout gives you.

Skips floating, fullscreen, stacked and tabbed containers (manual layouts
stay manual). No dependencies beyond swaymsg. A lock file keeps exactly one
instance across `exec_always` reloads.
"""
import fcntl
import json
import os
import subprocess
import sys
import time

LOCK = f"/run/user/{os.getuid()}/sway-autotiling-{os.path.basename(os.environ.get('SWAYSOCK', 'default'))}.lock"


def msg(*args):
    return subprocess.run(["swaymsg", *args], capture_output=True, text=True).stdout


def parent_of(tree, con_id):
    stack = [(tree, None)]
    while stack:
        node, parent = stack.pop()
        if node.get("id") == con_id:
            return parent
        for child in node.get("nodes", []):
            stack.append((child, node))
    return None


def handle(event):
    if event.get("change") not in ("focus", "new", "move", "floating"):
        return
    con = event.get("container") or {}
    if con.get("type") == "floating_con" or con.get("fullscreen_mode") == 1:
        return
    tree = json.loads(msg("-t", "get_tree") or "{}")
    parent = parent_of(tree, con.get("id"))
    if parent and parent.get("layout") in ("stacked", "tabbed"):
        return
    rect = con.get("rect") or {}
    w, h = rect.get("width", 0), rect.get("height", 0)
    if not w or not h:
        return
    want = "splitv" if h > w else "splith"
    current = con.get("layout")
    if (want == "splitv" and current != "splitv") or (want == "splith" and current != "splith"):
        msg(want)


def main():
    lock = open(LOCK, "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return 0  # already running
    while True:
        proc = subprocess.Popen(["swaymsg", "-t", "subscribe", "-m", '["window"]'],
                                stdout=subprocess.PIPE, text=True)
        for line in proc.stdout:
            try:
                handle(json.loads(line))
            except (ValueError, KeyError):
                continue
        sock = os.environ.get("SWAYSOCK", "")
        if sock and not os.path.exists(sock):
            return 0  # our sway is gone (logout) - don't linger
        time.sleep(1)  # transient IPC hiccup: resubscribe


if __name__ == "__main__":
    sys.exit(main())
