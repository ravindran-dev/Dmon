#!/usr/bin/env python3
"""Dmon shortcuts: turn the user's sway `bindsym` lines into readable rows.

    Super + Shift + Q      Close window                     Windows

Reads ~/.config/sway/config (or the path given), follows `set $var value`,
and describes each binding in plain words. Unknown commands fall back to a
cleaned-up version of the command, so nothing is ever hidden.
"""

import os
import re
import shlex
import sys
from pathlib import Path

KEY_NAMES = {
    "mod4": "Super", "mod1": "Alt", "ctrl": "Ctrl", "control": "Ctrl", "shift": "Shift", "super_l": "Super",
    "return": "Enter", "space": "Space", "escape": "Esc", "grave": "`", "print": "PrtSc",
    "left": "←", "right": "→", "up": "↑", "down": "↓", "tab": "Tab", "backspace": "Backspace",
    "xf86audioraisevolume": "Volume Up", "xf86audiolowervolume": "Volume Down", "xf86audiomute": "Mute",
    "xf86audiomicmute": "Mic Mute", "xf86monbrightnessup": "Brightness Up",
    "xf86monbrightnessdown": "Brightness Down", "xf86audioplay": "Play/Pause", "xf86audionext": "Next Track",
    "xf86audioprev": "Previous Track",
}

POPUPS = {
    "hub": "Open Dmon Hub", "launcher": "Open the app launcher", "notifications": "Open notifications",
    "power": "Power menu", "gpu": "GPU status",
    "hotspot": "Wi-Fi hotspot", "wallpaper": "Choose a wallpaper", "netspeed": "Network speed test",
    "wifi": "Wi-Fi", "bluetooth": "Bluetooth", "volume": "Volume", "calendar": "Calendar", "media": "Now playing", "clipboard": "Clipboard history",
}

SCRIPTS = {
    "power-menu.sh": "Power menu",
    "lock.sh": "Lock the screen", "show_keybindings.sh": "Show these shortcuts",
    "clipboard-popup.sh": "Clipboard history", "volume-osd.sh": None,
}

SCREENSHOT = {"full": "Screenshot: whole screen", "area": "Screenshot: select an area",
              "clip": "Screenshot: whole screen to clipboard", "area-copy": "Screenshot: area to clipboard"}


def key_label(combo: str, variables: dict) -> str:
    parts = []
    for part in combo.split("+"):
        part = variables.get(part, part)
        for sub in part.split("+"):
            parts.append(KEY_NAMES.get(sub.lower(), sub.upper() if len(sub) == 1 else sub))
    return " + ".join(parts)


def describe(cmd: str, variables: dict) -> tuple[str, str]:
    """(description, group)"""
    for name, value in variables.items():
        cmd = cmd.replace(name, value)
    cmd = re.sub(r"\s+#.*$", "", cmd).strip()
    first = cmd.split(" && ")[0]
    m = re.search(r"popup\.sh\"?\s+(\w+)", first)
    if m:
        return POPUPS.get(m.group(1), f"Open {m.group(1)}"), "Dmon"
    m = re.search(r"screenshot\.sh\s+([\w-]+)", first)
    if m:
        return SCREENSHOT.get(m.group(1), "Screenshot"), "Screenshots"
    m = re.search(r"launch\.sh\s+(.*)$", first)
    if m:
        try:
            name = shlex.split(m.group(1))[0]
        except ValueError:
            name = m.group(1).split()[0]
        return f"Open {name}", "Apps"
    for script, text in SCRIPTS.items():
        if script in first and text:
            return text, "Dmon"
    if "openwhispr" in first:
        return ("Voice dictation" if "toggle" in first else "Voice assistant"), "Apps"
    if "wallpaper.py" in first and "random" in first:
        return "Random wallpaper", "Dmon"
    if "makoctl dismiss" in first:
        return "Dismiss all notifications", "Dmon"
    if "set-sink-volume" in first:
        return ("Volume up" if "+" in first else "Volume down"), "Media"
    if "set-sink-mute" in first:
        return "Mute / unmute", "Media"
    if "brightnessctl" in first:
        return ("Brightness up" if "+" in first else "Brightness down"), "Media"
    if "playerctl" in first:
        return "Media: " + first.split("playerctl", 1)[1].strip(), "Media"

    simple = {
        "kill": ("Close window", "Windows"), "reload": ("Reload the desktop", "Dmon"),
        "fullscreen toggle": ("Fullscreen", "Windows"), "floating toggle": ("Float / tile window", "Windows"),
        "splith": ("Split horizontally", "Layout"), "splitv": ("Split vertically", "Layout"),
        "layout toggle split": ("Switch split direction", "Layout"), "layout tabbed": ("Tabbed layout", "Layout"),
        "layout stacking": ("Stacked layout", "Layout"), "exit": ("Log out", "Dmon"),
        "focus mode_toggle": ("Switch focus between floating and tiled", "Windows"),
        "scratchpad show": ("Show scratchpad", "Windows"), "move scratchpad": ("Send to scratchpad", "Windows"),
    }
    if cmd in simple:
        return simple[cmd]
    m = re.match(r"^focus (left|right|up|down)$", cmd)
    if m:
        return f"Focus window {m.group(1)}", "Windows"
    m = re.match(r"^move (left|right|up|down)$", cmd)
    if m:
        return f"Move window {m.group(1)}", "Windows"
    m = re.match(r"^workspace (?:number )?\"?([^\"]+)\"?$", cmd)
    if m:
        return f"Go to workspace {m.group(1)}", "Workspaces"
    m = re.match(r"^move (?:container )?to workspace (?:number )?\"?([^\"]+)\"?$", cmd)
    if m:
        return f"Move window to workspace {m.group(1)}", "Workspaces"
    m = re.match(r"^exec\s+(.*)$", cmd)
    if m:
        target = m.group(1)
        target = re.sub(r"^sh -c '(.*)'$", r"\1", target)
        prog = os.path.basename(target.split()[0].strip("\"'")) if target.split() else target
        return f"Run {prog}", "Apps"
    return cmd, "Other"


def rows(config: Path):
    variables = {}
    for raw in config.read_text().splitlines():
        line = raw.strip()
        m = re.match(r"^set\s+(\$\w+)\s+(.+)$", line)
        if m:
            variables[m.group(1)] = m.group(2).strip().strip('"')
            continue
        if not line.startswith("bindsym"):
            continue
        tokens = line.split()[1:]
        while tokens and tokens[0].startswith("--"):
            tokens.pop(0)
        if len(tokens) < 2:
            continue
        combo, cmd = tokens[0], " ".join(tokens[1:])
        desc, group = describe(cmd, variables)
        yield key_label(combo, variables), desc, group


def main() -> int:
    config = Path(sys.argv[1] if len(sys.argv) > 1 else
                  Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "sway/config")
    for key, desc, group in rows(config):
        print(f"{key:<24}  {desc:<52}  {group}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
