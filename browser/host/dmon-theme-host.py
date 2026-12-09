#!/usr/bin/env python3
"""Native-messaging helper for the Dmon New Tab extension.

Answers {"cmd": "tokens"} with the active Dmon theme (name, mode, colours) read
from ~/.config/dmon/theme/tokens.json, plus the login name for the greeting.
It reads that one file and nothing else.
"""
import getpass
import json
import os
import re
import struct
import sys
from pathlib import Path

TOKENS = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "dmon" / "theme" / "tokens.json"
HEX = re.compile(r"^#[0-9A-Fa-f]{6}$")


def read_message():
    raw = sys.stdin.buffer.read(4)
    if len(raw) < 4:
        return None
    (n,) = struct.unpack("=I", raw)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))


def send(obj):
    data = json.dumps(obj).encode("utf-8")
    sys.stdout.buffer.write(struct.pack("=I", len(data)) + data)
    sys.stdout.buffer.flush()


def tokens():
    try:
        t = json.loads(TOKENS.read_text())
    except (OSError, ValueError):
        return {"error": "no theme"}
    colors = {k: v for k, v in (t.get("colors") or {}).items() if isinstance(v, str) and HEX.match(v)}
    return {"name": str(t.get("name", "Dmon")), "mode": t.get("mode", "dark"), "colors": colors,
            "user": getpass.getuser().capitalize()}


def main():
    while True:
        msg = read_message()
        if msg is None:
            return
        send(tokens() if msg.get("cmd") == "tokens" else {"error": "unknown command"})


if __name__ == "__main__":
    main()
