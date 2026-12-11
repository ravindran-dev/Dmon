"""Send operation state to Dmon's launch toast over a private pipe."""

import json
import os
from pathlib import Path
import subprocess
import sys
import threading


class Progress:
    def __init__(self, title, subtitle, *, icon="document-send", delay=0.3):
        self.title = title
        self.subtitle = subtitle
        self.icon = icon
        self.delay = delay
        self.process = None
        self.previous = None

    def update(self, fraction=None, message=None):
        if self.process is None:
            config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
            toast = config / "sway" / "launch-toast.py"
            if not os.environ.get("WAYLAND_DISPLAY") or not toast.is_file():
                return
            try:
                self.process = subprocess.Popen(
                    [sys.executable, str(toast), "--icon", self.icon, "--sub", self.subtitle,
                     "--progress-stdin", "--delay", str(self.delay), "--", self.title],
                    stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                    text=True, start_new_session=True,
                )
            except OSError:
                return
        self._send({"fraction": fraction, "message": message or self.subtitle})

    def finish(self, result, message=None):
        self._send({"result": result, "message": message})
        self.close()

    def _send(self, event):
        if self.process is None or self.process.stdin.closed or event == self.previous:
            return
        try:
            self.process.stdin.write(json.dumps(event) + "\n")
            self.process.stdin.flush()
            self.previous = event
        except (BrokenPipeError, OSError):
            self.close()

    def close(self):
        if self.process is not None and not self.process.stdin.closed:
            try:
                self.process.stdin.close()
            except OSError:
                pass
            if self.process.poll() is None:
                threading.Thread(target=self.process.wait, daemon=True).start()
