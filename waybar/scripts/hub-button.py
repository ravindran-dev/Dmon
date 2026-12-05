#!/usr/bin/env python3
"""Waybar image entries for the Command Hub's native GTK button."""
import argparse
import json
import os
from pathlib import Path
import shlex
import tomllib

import popup_warm


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", default=os.environ.get("WAYBAR_OUTPUT_NAME"))
    args = parser.parse_args()
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    theme = config / "dmon/theme"
    data = Path(os.environ.get("DMON_DATA") or
                Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon")
    runtime = Path(popup_warm.RUN)
    active = popup_warm.active_pid(runtime / "hub-popup.pid") is not None
    if active and args.output:
        try:
            active = (runtime / "dmon-hub-output").read_text().strip() in {"", args.output}
        except OSError:
            pass
    mark = theme / ("panel-mark-active.svg" if active else "panel-mark.svg")
    if not mark.is_file():
        mark = theme / "panel-mark.svg"
    if not mark.is_file():
        mark = data / "assets/brand/svg/dmon-mark-small.svg"
    command = [str(Path(__file__).with_name("popup.sh")), "hub"]
    if args.output:
        command.extend(["--output", args.output])
    marker = "home-active" if active else "home-idle"
    try:
        with (config / "dmon/config.toml").open("rb") as preferences:
            if tomllib.load(preferences).get("appearance", {}).get("motion") in {"reduced", "off"}:
                marker += "-reduced"
    except (OSError, ValueError, AttributeError, TypeError):
        pass
    print(json.dumps([{
        "path": str(mark),
        "marker": marker,
        "tooltip": "Close Dmon Command Hub" if active else "Dmon Command Hub",
        "on-click": shlex.join(command),
    }]))


if __name__ == "__main__":
    main()
