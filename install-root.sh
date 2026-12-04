#!/usr/bin/env bash
# GRAPHITE root pieces in one step:  sudo ./install-root.sh
#   - hotspot helpers + polkit policy
#   - power daemon, runtime-PM udev rules, Intel-only SDDM greeter
set -euo pipefail
((EUID == 0)) || { echo "Run as root: sudo $0" >&2; exit 1; }
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# one script under two names: polkit grants rights per executable path
install -Dm755 "$REPO/hotspot/graphite-hotspot-helper" /usr/local/bin/graphite-hotspot-helper
install -Dm755 "$REPO/hotspot/graphite-hotspot-helper" /usr/local/bin/graphite-hotspot-ap
install -Dm644 "$REPO/hotspot/org.graphite.hotspot.policy" /usr/share/polkit-1/actions/org.graphite.hotspot.policy
echo "installed hotspot helpers + polkit policy"

bash "$REPO/sway/scripts/install-battery-tuning.sh"
