#!/usr/bin/env python3
"""Show source names while returning the exact option supplied by the portal."""

import os
from pathlib import Path
import re
import signal
import subprocess
import sys


def main():
    choices = [line for line in sys.stdin.read().split("\n") if line]
    if not choices:
        return

    labels = [re.sub(r" \([0-9a-f]{32}\)$", "", line) if line.startswith("Window: ") else line
              for line in choices]
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    height = 72 + 36 * min(len(choices), 7)
    try:
        chooser = subprocess.Popen(
            ["wofi", "--dmenu", "--conf", str(config / "wofi/screen-share-config"), "--height", str(height)],
            text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        )
    except OSError:
        return

    def cancel(*_):
        chooser.terminate()

    for event in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(event, cancel)
    output, _ = chooser.communicate("\n".join(labels) + "\n")
    selection = output.strip()
    if chooser.returncode == 0 and selection.isdecimal():
        index = int(selection)
        if 0 <= index < len(choices):
            print(choices[index])


if __name__ == "__main__":
    main()
