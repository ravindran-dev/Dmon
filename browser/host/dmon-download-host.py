#!/usr/bin/env python3
"""Native messaging endpoint for Firefox download progress."""

import json
import os
from pathlib import Path
import struct
import sys

data = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon"
sys.path[:0] = [str(data / "lib"), str(Path(__file__).resolve().parents[2] / "core/lib")]
from dmon_progress import Progress  # noqa: E402


def messages(stream):
    while len(header := stream.read(4)) == 4:
        size, = struct.unpack("=I", header)
        if not 0 < size <= 16_384:
            return
        payload = stream.read(size)
        if len(payload) != size:
            return
        try:
            value = json.loads(payload)
        except (ValueError, UnicodeError):
            return
        if isinstance(value, dict):
            yield value


def main():
    active = {}
    try:
        for event in messages(sys.stdin.buffer):
            download_id = event.get("id")
            if type(download_id) is not int or download_id < 0:
                continue
            result = event.get("result")
            if result in ("complete", "failed", "cancelled"):
                job = active.pop(download_id, None)
                if job is not None:
                    job.finish(result)
                continue
            name = event.get("name")
            if not isinstance(name, str) or not name or len(name) > 1024:
                continue
            if download_id not in active:
                if len(active) == 4:
                    continue
                title = Path(name).name[:160]
                active[download_id] = Progress(title, "Downloading", icon="folder-download-symbolic", delay=0)
            fraction = event.get("fraction")
            if type(fraction) not in (int, float) or not 0 <= fraction <= 1:
                fraction = None
            active[download_id].update(fraction, "Paused" if event.get("paused") is True else "Downloading")
    finally:
        for job in active.values():
            job.close()


if __name__ == "__main__":
    main()
