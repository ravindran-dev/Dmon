"""Shared paths, window labels and JSONL helpers for the AI usage monitor.

Everything here is local-only: no network, no credentials. Paths follow XDG.
"""
import json
import os
import time
from pathlib import Path

HOME = Path.home()
RUNTIME = Path(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")) / "ai-usage"
STATE_FILE = RUNTIME / "state.json"
DAEMON_PID = RUNTIME / "daemon.pid"
DATA_DIR = Path(os.environ.get("XDG_STATE_HOME", HOME / ".local/state")) / "ai-usage"
CONFIG_FILE = Path(os.environ.get("XDG_CONFIG_HOME", HOME / ".config")) / "ai-usage/config.json"
WAYBAR_SIGNAL = 9            # waybar "signal": 9  ->  pkill -RTMIN+9 waybar


def window_label(minutes):
    """Human name for a limit window, from its REAL length (never assumed)."""
    if minutes is None:
        return "Limit"
    known = {300: "5-hour", 1440: "Daily", 10080: "Weekly", 43200: "30-day", 44640: "Monthly"}
    if minutes in known:
        return known[minutes]
    if minutes % 1440 == 0:
        return f"{minutes // 1440}-day"
    if minutes % 60 == 0:
        return f"{minutes // 60}-hour"
    return f"{minutes}-minute"


def now():
    return time.time()


def today_start():
    t = time.localtime()
    return time.mktime((t.tm_year, t.tm_mon, t.tm_mday, 0, 0, 0, 0, 0, -1))


def parse_iso(ts):
    """ISO-8601 (with Z or offset) -> epoch seconds, or None."""
    if not ts:
        return None
    from datetime import datetime
    try:
        return datetime.fromisoformat(str(ts).replace("Z", "+00:00")).timestamp()
    except ValueError:
        return None


class IncrementalJsonl:
    """Reads only bytes appended since the last call (per file), so large
    session logs are never re-scanned. Truncated/rotated files restart at 0."""

    def __init__(self):
        self.offsets = {}

    def new_records(self, path):
        path = str(path)
        try:
            size = os.path.getsize(path)
        except OSError:
            self.offsets.pop(path, None)
            return
        off = self.offsets.get(path, 0)
        if size < off:
            off = 0
        if size == off:
            return
        # stream in 1 MB chunks: session logs reach tens of MB and must never
        # be loaded whole (that pushed the service to its memory cap)
        with open(path, "rb") as f:
            f.seek(off)
            carry = b""
            while True:
                chunk = f.read(1 << 20)
                if not chunk:
                    break
                lines = (carry + chunk).split(b"\n")
                carry = lines.pop()               # partial last line
                for line in lines:
                    off += len(line) + 1
                    if not line.strip():
                        continue
                    try:
                        yield json.loads(line)
                    except ValueError:
                        continue
        self.offsets[path] = off                  # the partial tail is re-read next time


def tail_records(path, max_bytes=4_000_000, needle=None):
    """Newest-first records from the END of a (possibly huge) JSONL file."""
    try:
        size = os.path.getsize(path)
        with open(path, "rb") as f:
            f.seek(max(0, size - max_bytes))
            data = f.read()
    except OSError:
        return
    lines = data.split(b"\n")
    if size > max_bytes:
        lines = lines[1:]          # first line is probably cut
    for line in reversed(lines):
        if needle and needle not in line:
            continue
        try:
            yield json.loads(line)
        except ValueError:
            continue
