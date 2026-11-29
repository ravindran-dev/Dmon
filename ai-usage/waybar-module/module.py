#!/usr/bin/env python3
"""Waybar exec: print the AI usage module JSON from the daemon's state file.
(waybar: "interval": 10, "signal": 9 - the daemon pokes it on changes)"""
import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from common import STATE_FILE  # noqa: E402
import waybar_text  # noqa: E402

parser = argparse.ArgumentParser(add_help=False)
parser.add_argument("--provider", choices=waybar_text.PROVIDERS, default=None)
args, _ = parser.parse_known_args()

try:
    state = json.loads(STATE_FILE.read_text())
except (OSError, ValueError):
    state = None

if args.provider:
    print(json.dumps(waybar_text.render_provider(state, args.provider)))
else:
    print(json.dumps(waybar_text.render(state)))
