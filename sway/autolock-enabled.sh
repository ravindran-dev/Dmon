#!/bin/sh
# Exit 0 if automatic screen lock is enabled in dmon config (default: enabled).
cfg="${XDG_CONFIG_HOME:-$HOME/.config}/dmon/config.toml"
[ -f "$cfg" ] || exit 0
command -v python3 >/dev/null 2>&1 || exit 0
exec python3 -c '
import sys, tomllib
try:
    with open(sys.argv[1], "rb") as f:
        d = tomllib.load(f)
    sys.exit(0 if d.get("lock", {}).get("autolock", True) is not False else 1)
except Exception:
    sys.exit(0)
' "$cfg"
