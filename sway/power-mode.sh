#!/bin/sh
# Wrapper launching GRAPHITE's single-instance D-Bus power-mode daemon.
exec python3 "$(dirname "$0")/power-mode.py" "$@"
