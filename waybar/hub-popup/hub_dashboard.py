"""Data for the Command Hub dashboard: recent files and system load."""
import os
from pathlib import Path
import shutil
import time

FOLDERS = ("Documents", "Downloads", "Pictures", "Desktop", "Videos", "Music")


def user_files(home, limit=4000):
    """Files under the usual user folders, three levels deep, hidden ones skipped."""
    found = []
    for name in FOLDERS:
        base = home / name
        for directory, folders, files in os.walk(base):
            depth = len(Path(directory).relative_to(base).parts)
            folders[:] = [] if depth >= 2 else [f for f in folders if not f.startswith(".")]
            found += [Path(directory) / f for f in files if not f.startswith(".")]
            if len(found) >= limit:
                return found[:limit]
    return found


def recent_files(paths, count):
    """The newest (path, modified time) pairs; files that vanish are skipped."""
    stamped = []
    for path in paths:
        try:
            stamped.append((path.stat().st_mtime, path))
        except OSError:
            pass
    return [(path, when) for when, path in sorted(stamped, reverse=True)[:count]]


def age(when, now=None):
    seconds = max(0, (time.time() if now is None else now) - when)
    if seconds < 60:
        return "now"
    for size, unit in ((86400, "d"), (3600, "h"), (60, "min")):
        if seconds >= size:
            return f"{int(seconds // size)} {unit} ago"


def cpu_times(text):
    """(busy, total) jiffies from the first line of /proc/stat."""
    values = [int(v) for v in text.split("\n", 1)[0].split()[1:9]]
    total = sum(values)
    return total - values[3] - values[4], total


def memory(text):
    """(used, total) bytes from /proc/meminfo."""
    fields = dict(line.split(":", 1) for line in text.splitlines() if ":" in line)
    total = int(fields["MemTotal"].split()[0]) * 1024
    return total - int(fields["MemAvailable"].split()[0]) * 1024, total


def disk(path):
    usage = shutil.disk_usage(path)
    return usage.used, usage.total


def gib(used, total):
    return f"{used / 2**30:.1f} / {total / 2**30:.0f} GB"
