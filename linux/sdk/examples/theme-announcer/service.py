#!/usr/bin/env python3
"""Theme Announcer - a Dmon background extension.

Started by Dmon Core (`extensions.start`), which passes DMON_CORE_TOKEN so its
requests are limited to the permissions in dmon-extension.json.
Subscribes to workspace and theme events and reacts to them.
"""
import os
import sys

for lib in ("/usr/share/dmon/lib", os.path.expanduser("~/.local/share/dmon/lib")):
    if os.path.isfile(os.path.join(lib, "dmon_ipc.py")):
        sys.path.insert(0, lib)
import dmon_ipc  # noqa: E402


def handle(event: dict, client: dmon_ipc.Client) -> None:
    if event["event"] == "theme.changed":
        name = (event.get("data") or {}).get("name") or "a new theme"
        print(f"theme changed to {name}", flush=True)


def main() -> int:
    try:
        with dmon_ipc.Client(timeout=5) as events, dmon_ipc.Client(timeout=5) as calls:
            for ev in events.subscribe(["theme", "sway.workspace"]):
                handle(ev, calls)
    except dmon_ipc.IPCError as e:
        print(f"Theme Announcer: {e.message}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
