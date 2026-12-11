#!/usr/bin/env python3
"""Publish hotspot state to Waybar without loading GTK."""
import json
import sys

import hotspot_ctl as ctl

PROFILE = "Waybar-Hotspot"


def snapshot():
    concurrent = ctl.concurrent_active()
    on = concurrent or ctl.profile_active(PROFILE)
    tip = ("Hotspot on" + (" · Wi-Fi stays connected" if concurrent else " · Uses the Wi-Fi adapter")
           if on else "Hotspot off") + "\nLeft click: settings\nRight click: toggle"
    css_class = "active" if on else "inactive"
    return {"text": "on" if on else "off", "alt": css_class, "class": css_class, "tooltip": tip}


def watch():
    from gi.repository import GLib

    previous = None
    pending = 0

    def refresh():
        nonlocal pending, previous
        pending = 0
        current = snapshot()
        if current != previous:
            print(json.dumps(current), flush=True)
            previous = current
        return GLib.SOURCE_REMOVE

    def changed():
        nonlocal pending
        if not pending:
            pending = GLib.idle_add(refresh)

    monitor = ctl.HotspotMonitor(changed)
    try:
        refresh()
        GLib.MainLoop().run()
    finally:
        monitor.close()


if __name__ == "__main__":
    if "--watch" in sys.argv:
        watch()
    else:
        print(json.dumps(snapshot()))
