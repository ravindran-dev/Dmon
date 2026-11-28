#!/usr/bin/env python3
"""Waybar exec: print the AI usage module JSON from the daemon's state file.
(waybar: "interval": 10, "signal": 9 - the daemon pokes it on changes)"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from common import STATE_FILE  # noqa: E402
import waybar_text  # noqa: E402

try:
    state = json.loads(STATE_FILE.read_text())
except (OSError, ValueError):
    state = None
print(json.dumps(waybar_text.render(state)))
