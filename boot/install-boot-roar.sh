#!/usr/bin/env bash
# Install the synchronized boot cue after updating the active Plymouth theme.
set -euo pipefail

if (( EUID != 0 )); then
  echo "Run as root: sudo bash $0" >&2
  exit 1
fi
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
grep -qF 'dmon:lion-reveal' /usr/share/plymouth/themes/dmon/dmon.script || {
  echo "Update the active Dmon Plymouth theme before enabling its roar." >&2
  exit 1
}
install -Dm644 "$HERE/dmon-boot-roar.py" /usr/lib/dmon/dmon-boot-roar.py
install -Dm644 "$HERE/../assets/sounds/dmon-roar.wav" /usr/share/dmon/boot-roar/dmon-roar.wav
install -Dm644 "$HERE/dmon-boot-roar.service" /etc/systemd/system/dmon-boot-roar.service
systemctl daemon-reload
systemctl enable dmon-boot-roar.service
