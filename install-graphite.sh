#!/usr/bin/env bash
# Compatibility shim: GRAPHITE is now Dmon. Use ./install-dmon.sh.
exec "$(dirname "$(readlink -f "$0")")/install-dmon.sh" "$@"
