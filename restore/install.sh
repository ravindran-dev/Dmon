#!/usr/bin/env bash
# Restore points before every update:  sudo ./restore/install.sh
set -euo pipefail
((EUID == 0)) || { echo "Run as root: sudo $0" >&2; exit 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
helpers="$("$HERE/../rust/dmon-root/build.sh")"
install -Dm755 "$helpers/dmon-restore" /usr/local/libexec/dmon-restore
install -Dm644 "$HERE/org.dmon.restore.policy" /usr/share/polkit-1/actions/org.dmon.restore.policy
install -Dm644 "$HERE/05-dmon-restore.hook" /etc/pacman.d/hooks/05-dmon-restore.hook
echo "installed restore points"
