#!/bin/sh
# Secure the session before any potentially slow disk or brightness operation.
S="${XDG_CONFIG_HOME:-$HOME/.config}/sway"
"$S/lock.sh" || exit 1
"$S/brightness.sh" save 2>/dev/null || true
sync
