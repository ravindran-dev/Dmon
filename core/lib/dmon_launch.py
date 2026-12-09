"""Show the Dmon Launch toast (bottom-right "app is opening") for a launched app."""
from __future__ import annotations

import os
from pathlib import Path

from gi.repository import GLib

TOAST = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "sway" / "launch-toast.py"


def announce(app_info) -> None:
    """app_info: a Gio.AppInfo. Never raises - the toast is only decoration."""
    try:
        if not TOAST.is_file():
            return
        tokens = set()
        app_id = (app_info.get_id() or "").removesuffix(".desktop")
        tokens.add(app_id.split(".")[-1] if app_id.count(".") >= 2 else app_id)
        tokens.add(app_id)
        wm = getattr(app_info, "get_startup_wm_class", lambda: None)()
        if wm:
            tokens.add(wm)
        exe = app_info.get_executable() or ""
        tokens.add(Path(exe).name)
        tokens.add(app_info.get_name() or "")
        icon = app_info.get_icon()
        argv = ["python3", str(TOAST), app_info.get_display_name() or app_id,
                "--icon", (icon.to_string() if icon else ""),
                "--match", ",".join(sorted(t for t in tokens if t and len(t) >= 3))]
        GLib.spawn_async(argv, flags=GLib.SpawnFlags.SEARCH_PATH)
    except Exception:
        pass
