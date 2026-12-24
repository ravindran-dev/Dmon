#!/usr/bin/env bash
# Root pieces of Dmon Shield and Focus mode:  sudo ./shield/install.sh
# Installs them only. The firewall stays off until you switch it on.
set -euo pipefail
((EUID == 0)) || { echo "Run as root: sudo $0" >&2; exit 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
install -Dm755 "$HERE/dmon-shield" /usr/local/libexec/dmon-shield
install -Dm755 "$HERE/dmon-focus-sites" /usr/local/libexec/dmon-focus-sites
install -Dm644 "$HERE/dmon-firewall.service" /etc/systemd/system/dmon-firewall.service
install -Dm644 "$HERE/org.dmon.shield.policy" /usr/share/polkit-1/actions/org.dmon.shield.policy
systemctl daemon-reload
if systemctl is-active --quiet dmon-firewall.service; then systemctl reload dmon-firewall.service; fi
echo "installed the firewall and focus helpers"
