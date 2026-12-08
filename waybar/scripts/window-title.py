#!/usr/bin/env python3
"""GRAPHITE waybar window title with a smooth activity loader.

Replaces sway/window. Follows the focused window over sway's IPC event
stream. When the title starts with a CLI spinner glyph (Claude Code cycles
◐/◑, others use braille or ✳✶✻ frames) those 1-char frames are stripped and
replaced by our own 14 fps circular loader (a sweeping ring, theme grey). Fixed width while running, so the
centred module never jitters.

Prints one JSON object per line for waybar (return-type json).
"""
import html
import json
import os
import subprocess
import sys
import threading
import time
import sys as _sys, os as _os
_sys.path.insert(0, _os.path.expanduser("~/.local/share/dmon/lib"))
try:
    from dmon_theme import hex_ as _tok, rgb as _rgb
except ImportError:  # Dmon Core not installed: keep the Void defaults
    _V = {"fg": "#F4F6F8", "fg2": "#A4ADB8", "fg3": "#747E8A", "accent": "#B8F53D", "bg1": "#101419", "surface": "#181D24", "faint": "#46505C"}
    def _tok(n): return _V.get(n, "#F4F6F8")
    def _rgb(n):
        h = _tok(n).lstrip("#"); return tuple(int(h[i:i+2], 16) / 255 for i in (0, 2, 4))


MAX_LEN = 26
FPS = 14
SAVER_FLAG = os.path.join(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"), "graphite-saver")
SPINNER = set("◐◑◒◓◴◵◶◷✢✳✶✻✽·⋅∙●○◌◍◎⣾⣽⣻⢿⡿⣟⣯⣷⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏|/-\\")

state = {"title": "", "lock": threading.Lock(), "changed": threading.Event()}


def split_spinner(title):
    """('busy', rest) if the title starts with a spinner frame, else (False, title)."""
    t = title.lstrip()
    if len(t) >= 2 and (t[0] in SPINNER or 0x2800 <= ord(t[0]) <= 0x28FF) and t[1] == " ":
        return True, t[2:]
    return False, title


# Circular loader: 28 outlined moon-phase frames (Nerd Fonts weather set,
# U+E3C8..U+E3E3) - a seamless sweep full -> new -> full, so the loop has no
# visible restart. Same glyph advance + same span attributes every frame:
# the line height and module width never change, so the title can't shake.
FRAMES = [chr(c) for c in range(0xE3C8, 0xE3E4)]


def loader(phase):
    i = int(phase * len(FRAMES)) % len(FRAMES)
    return f"<span color='{_tok("accent")}' size='11264'>{FRAMES[i]}</span>"


def clip(s):
    return s if len(s) <= MAX_LEN else s[: MAX_LEN - 1] + "…"


def emit(busy, rest, phase=0.0):
    if not rest and not busy:
        out = {
            "text": "<span font_family='JetBrainsMono Nerd Font' fgalpha='78%'>󰂚</span>",
            "class": "empty",
            "tooltip": "Notifications &amp; Active Window",
        }
    else:
        text = html.escape(clip(rest))
        if busy:
            text = loader(phase) + "  " + text
        else:
            text = "<span font_family='JetBrainsMono Nerd Font' fgalpha='78%'>󰖯 </span>" + text
        out = {"text": text, "class": "busy" if busy else "idle", "tooltip": html.escape(rest)}
    sys.stdout.write(json.dumps(out) + "\n")
    sys.stdout.flush()


def focused_title():
    try:
        tree = json.loads(subprocess.run(["swaymsg", "-t", "get_tree"], capture_output=True, text=True).stdout)
    except (ValueError, OSError):
        return None
    stack = [tree]
    while stack:
        n = stack.pop()
        if n.get("focused") and n.get("type") in ("con", "floating_con"):
            return n.get("name") or ""
        if n.get("focused") and n.get("type") == "workspace":
            return ""
        stack.extend(n.get("nodes", []) + n.get("floating_nodes", []))
    # Layer-shell popup has keyboard focus: keep the current window title.
    return None


def event_title(line):
    """Title carried by a window event; None to ignore it, False if unknown."""
    try:
        ev = json.loads(line)
    except ValueError:
        return False
    con = ev.get("container")
    if con and ev.get("change") in ("focus", "title"):
        return con.get("name") or "" if con.get("focused") else None
    return False


def watch():
    """Re-read the focused title on every window/workspace event."""
    while True:
        proc = subprocess.Popen(["swaymsg", "-t", "subscribe", "-m", '["window","workspace"]'],
                                stdout=subprocess.PIPE, text=True)
        for line in proc.stdout:
            title = event_title(line)
            if title is False:          # event doesn't carry it: ask sway
                title = focused_title()
            if title is None:
                continue
            with state["lock"]:
                if title != state["title"]:
                    state["title"] = title
                    state["changed"].set()
        time.sleep(1)  # sway restarted / reloaded - resubscribe


def main():
    state["title"] = focused_title() or ""
    threading.Thread(target=watch, daemon=True).start()
    last = None
    phase = 0.0
    while True:
        with state["lock"]:
            title = state["title"]
            state["changed"].clear()
        busy, rest = split_spinner(title)
        if busy and os.path.exists(SAVER_FLAG):
            if (busy, rest) != last:        # power-saver: one still frame, no 14 fps redraw
                emit(True, rest)
            last = (busy, rest)
            state["changed"].wait(5)
            continue
        if busy:
            emit(True, rest, phase)
            phase = (phase + 1.0 / (FPS * 2.0)) % 1.0   # one turn / 2 s
            state["changed"].wait(1.0 / FPS)
        else:
            if (busy, rest) != last:
                emit(False, rest)
            last = (busy, rest)
            state["changed"].wait(5)
            continue
        last = (busy, rest)


if __name__ == "__main__":
    try:
        main()
    except (BrokenPipeError, KeyboardInterrupt):
        pass
