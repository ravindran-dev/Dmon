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
DEFAULT_ICON = "\U000F05AF"  # 󰖯

# Verified against JetBrainsMono Nerd Font; matched by normalized app_id/class.
_APP_ICON_RULES = (
    # Browsers
    (("firefox", "firefox-esr", "firefoxdeveloperedition", "firefox-developer-edition", "nightly"), "\U000F0239"),
    (("google-chrome", "chromium", "chromium-browser", "chrome", "ungoogled-chromium"), "\U000F02AF"),
    (("brave", "brave-browser", "zen", "zen-browser", "zen-alpha", "librewolf",
      "waterfox", "vivaldi", "vivaldi-stable", "opera", "microsoft-edge", "edge",
      "epiphany", "falkon", "qutebrowser", "tor-browser"), "\U000F059F"),
    # Terminals
    (("kitty", "foot", "footclient", "alacritty", "wezterm", "ghostty",
      "konsole", "gnome-terminal", "xfce4-terminal", "terminator", "tilix",
      "st", "urxvt", "rio"), "\U000F018D"),
    # Editors & IDEs
    (("neovim", "nvim", "neovide", "goneovim"), "\uE6AE"),
    (("vim", "gvim"), "\uE62B"),
    (("code", "code-oss", "vscodium", "codium", "code-url-handler", "cursor",
      "windsurf", "zed", "sublime_text", "gedit", "kate", "mousepad", "helix"), "\U000F0A1E"),
    # AI & Agents
    (("antigravity", "claude", "claude-desktop", "chatgpt", "ollama"), "\U000F06A9"),
    # Files
    (("thunar", "nautilus", "dolphin", "nemo", "pcmanfm", "pcmanfm-qt",
      "ranger", "yazi", "arkfm"), "\U000F024B"),
    # Communication & Mail
    (("discord", "vesktop", "webcord", "armcord", "legcord"), "\U000F066F"),
    (("slack",), "\U000F04B1"),
    (("telegram", "telegram-desktop", "telegramdesktop", "ayugram"), "\uF2C6"),
    (("thunderbird", "betterbird", "geary", "evolution"), "\U000F01EE"),
    # Media & Documents
    (("spotify",), "\U000F04C7"),
    (("hertix", "rhythmbox", "amberol", "elisa", "audacious", "clementine", "lollypop", "cmus"), "\U000F075A"),
    (("vlc",), "\U000F057C"),
    (("mpv", "celluloid", "totem", "haruna", "obs", "obs-studio"), "\U000F0567"),
    (("imv", "feh", "loupe", "eog", "gwenview", "ristretto", "swappy",
      "gimp", "inkscape", "krita"), "\U000F02E9"),
    (("zathura", "evince", "okular", "papers", "mupdf"), "\U000F0226"),
    # Gaming & System
    (("steam", "heroic", "lutris", "prismlauncher"), "\U000F04D3"),
    (("pavucontrol", "easyeffects", "blueman-manager", "nm-connection-editor",
      "gnome-control-center", "nwg-look", "qt6ct", "qt5ct", "dmon"), "\U000F0493"),
)

_EXACT_APP_ICONS = {name: icon for names, icon in _APP_ICON_RULES for name in names}
_SUBSTR_APP_ICONS = tuple(
    (name, icon)
    for names, icon in _APP_ICON_RULES
    for name in sorted(names, key=len, reverse=True)
    if len(name) >= 3
)

state = {"title": "", "app_id": "", "lock": threading.Lock(), "changed": threading.Event()}


def _normalize_app(raw):
    token = (raw or "").strip().lower()
    if token.endswith(".desktop"):
        token = token[:-8]
    if "." in token and token.count(".") >= 2:
        parts = [p for p in token.split(".") if p and p not in ("org", "com", "net", "io", "app", "desktop")]
        if parts:
            token = parts[-1]
    return token


def window_icon(app_id, title=""):
    """Pick a Nerd Font glyph for the focused window's app_id or fallback title."""
    raw = (app_id or "").strip().lower()
    norm = _normalize_app(app_id)
    for candidate in (norm, raw):
        if candidate in _EXACT_APP_ICONS:
            return _EXACT_APP_ICONS[candidate]
    for candidate in (norm, raw):
        if candidate:
            for key, icon in _SUBSTR_APP_ICONS:
                if key in candidate:
                    return icon
    # Fallback to title only when Sway did not expose an app_id/class.
    if not raw and title:
        low_title = title.lower()
        for key, icon in _SUBSTR_APP_ICONS:
            if key in low_title:
                return icon
    return DEFAULT_ICON


def con_app_id(con):
    wp = con.get("window_properties") or {}
    return (con.get("app_id") or wp.get("class") or wp.get("instance") or "").strip()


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


def emit(busy, rest, app_id="", phase=0.0):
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
            icon = window_icon(app_id, rest)
            text = f"<span font_family='JetBrainsMono Nerd Font' fgalpha='78%'>{icon} </span>" + text
        out = {"text": text, "class": "busy" if busy else "idle", "tooltip": html.escape(rest)}
    sys.stdout.write(json.dumps(out) + "\n")
    sys.stdout.flush()


def focused_window():
    try:
        tree = json.loads(subprocess.run(["swaymsg", "-t", "get_tree"], capture_output=True, text=True).stdout)
    except (ValueError, OSError):
        return None
    stack = [tree]
    while stack:
        n = stack.pop()
        if n.get("focused") and n.get("type") in ("con", "floating_con"):
            return con_app_id(n), n.get("name") or ""
        if n.get("focused") and n.get("type") == "workspace":
            return "", ""
        stack.extend(n.get("nodes", []) + n.get("floating_nodes", []))
    # Layer-shell popup has keyboard focus: keep the current window title.
    return None


def event_window(line):
    """(app_id, title) carried by a window event; None to ignore, False if unknown."""
    try:
        ev = json.loads(line)
    except ValueError:
        return False
    con = ev.get("container")
    if con and ev.get("change") in ("focus", "title"):
        return (con_app_id(con), con.get("name") or "") if con.get("focused") else None
    return False


def watch():
    """Re-read the focused window on every window/workspace event."""
    while True:
        proc = subprocess.Popen(["swaymsg", "-t", "subscribe", "-m", '["window","workspace"]'],
                                stdout=subprocess.PIPE, text=True)
        for line in proc.stdout:
            win = event_window(line)
            if win is False:          # event doesn't carry it: ask sway
                win = focused_window()
            if win is None:
                continue
            app_id, title = win
            with state["lock"]:
                if title != state["title"] or app_id != state["app_id"]:
                    state["app_id"] = app_id
                    state["title"] = title
                    state["changed"].set()
        time.sleep(1)  # sway restarted / reloaded - resubscribe


def main():
    initial = focused_window()
    if initial is not None:
        state["app_id"], state["title"] = initial
    threading.Thread(target=watch, daemon=True).start()
    last = None
    phase = 0.0
    while True:
        with state["lock"]:
            app_id = state["app_id"]
            title = state["title"]
            state["changed"].clear()
        busy, rest = split_spinner(title)
        if busy and os.path.exists(SAVER_FLAG):
            if (busy, rest, app_id) != last:        # power-saver: one still frame, no 14 fps redraw
                emit(True, rest, app_id)
            last = (busy, rest, app_id)
            state["changed"].wait(5)
            continue
        if busy:
            emit(True, rest, app_id, phase)
            phase = (phase + 1.0 / (FPS * 2.0)) % 1.0   # one turn / 2 s
            state["changed"].wait(1.0 / FPS)
        else:
            if (busy, rest, app_id) != last:
                emit(False, rest, app_id)
            last = (busy, rest, app_id)
            state["changed"].wait(5)
            continue
        last = (busy, rest, app_id)


if __name__ == "__main__":
    try:
        main()
    except (BrokenPipeError, KeyboardInterrupt):
        pass
