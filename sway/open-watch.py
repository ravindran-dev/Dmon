#!/usr/bin/env python3
"""Show the Dmon loading toast while a file is being opened.

GIO announces every launch it makes (Thunar double-click, "Open with", file
dialogs) on the session bus. Launches that carry a file get the same toast as
apps started from a keybinding, until the window appears.
"""
import fcntl
import os
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import unquote, urlsplit

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

RUNTIME = Path(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/runtime-{os.getuid()}")
TOAST = Path(__file__).resolve().with_name("launch-toast.py")
_last: dict[tuple, float] = {}


def file_name(uri: str) -> str:
    path = unquote(urlsplit(uri).path).rstrip("/")
    return os.path.basename(path) or uri.rstrip("/").split("/")[-1] or uri


def app_details(desktop_file: str) -> tuple[str, str, str]:
    """(name, icon, window identifiers) from the launched .desktop file."""
    keys = GLib.KeyFile()
    try:
        keys.load_from_file(desktop_file, GLib.KeyFileFlags.NONE)
    except GLib.Error:
        return "app", "text-x-generic", ""

    def get(key: str) -> str:
        try:
            return keys.get_locale_string("Desktop Entry", key, None)
        except GLib.Error:
            return ""

    words = get("Exec").split()
    while words and (words[0] == "env" or "=" in words[0]):
        words.pop(0)
    stem = Path(desktop_file).stem
    tokens = {t.lower() for t in (stem, stem.split(".")[-1], get("StartupWMClass"),
                                  os.path.basename(words[0]) if words else "")}
    return (get("Name") or stem, get("Icon") or "text-x-generic",
            ",".join(sorted(t for t in tokens if len(t) >= 3 and t not in ("desktop", "org"))))


def toast_command(desktop_file: str, pid: int, uris: list[str], before_ids: str) -> list[str] | None:
    if not uris:                       # an app started without a file: not our job
        return None
    app, icon, match = app_details(desktop_file)
    name = file_name(uris[0]) + (f" +{len(uris) - 1}" if len(uris) > 1 else "")
    command = [sys.executable, str(TOAST), name, "--icon", icon, "--match", match,
               "--sub", f"Opening in {app}", "--done", "Opened", "--before-ids", before_ids]
    return command + (["--pid", str(pid)] if pid > 0 else [])


def window_ids() -> str:
    try:
        tree = subprocess.run(["swaymsg", "-r", "-t", "get_tree"], capture_output=True, text=True, timeout=1).stdout
    except (OSError, subprocess.TimeoutExpired):
        return ""
    import json
    ids, stack = [], [json.loads(tree or "{}")]
    while stack:
        node = stack.pop()
        if node.get("type") in ("con", "floating_con"):
            ids.append(str(node.get("id")))
        stack += node.get("nodes", []) + node.get("floating_nodes", [])
    return ",".join(ids)


def on_launched(_bus, _sender, _path, _iface, _signal, parameters):
    raw, _display, pid, uris, _extra = parameters.unpack()
    desktop_file = bytes(raw).rstrip(b"\0").decode(errors="replace")
    key, now = (desktop_file, tuple(uris)), time.monotonic()
    if now - _last.get(key, -10) < 1.0:
        return
    _last[key] = now
    command = toast_command(desktop_file, pid, uris, window_ids())
    if command and TOAST.is_file():
        subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)


def main() -> int:
    import signal
    signal.signal(signal.SIGCHLD, signal.SIG_IGN)          # finished toasts leave no zombies
    RUNTIME.mkdir(parents=True, exist_ok=True)
    lock = open(RUNTIME / "dmon-open-watch.lock", "a+")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        return 0
    bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    bus.signal_subscribe(None, "org.gtk.gio.DesktopAppInfo", "Launched", "/org/gtk/gio/DesktopAppInfo",
                         None, Gio.DBusSignalFlags.NONE, on_launched)
    GLib.MainLoop().run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
