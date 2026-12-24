#!/usr/bin/env bash
# GRAPHITE root pieces in one step:  sudo ./install-root.sh
#   - hotspot helpers + polkit policy
#   - firewall and focus helpers (the firewall stays off until switched on)
#   - power daemon, runtime-PM udev rules, Intel-only SDDM greeter
set -euo pipefail
((EUID == 0)) || { echo "Run as root: sudo $0" >&2; exit 1; }
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# one script under two names: polkit grants rights per executable path
install -Dm755 "$REPO/hotspot/graphite-hotspot-helper" /usr/local/bin/graphite-hotspot-helper
install -Dm755 "$REPO/hotspot/graphite-hotspot-helper" /usr/local/bin/graphite-hotspot-ap
install -Dm644 "$REPO/hotspot/org.graphite.hotspot.policy" /usr/share/polkit-1/actions/org.graphite.hotspot.policy
hotspot_nm_config=/etc/NetworkManager/conf.d/90-graphite-hotspot.conf
if ! cmp -s "$REPO/hotspot/90-graphite-hotspot.conf" "$hotspot_nm_config"; then
  install -Dm644 "$REPO/hotspot/90-graphite-hotspot.conf" "$hotspot_nm_config"
  if command -v nmcli >/dev/null && systemctl is-active --quiet NetworkManager.service; then
    nmcli general reload conf
  fi
fi
echo "installed hotspot helpers, polkit policy, and NetworkManager configuration"

bash "$REPO/shield/install.sh"
bash "$REPO/restore/install.sh"
bash "$REPO/sway/scripts/install-battery-tuning.sh"
