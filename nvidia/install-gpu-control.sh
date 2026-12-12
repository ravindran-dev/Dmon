#!/usr/bin/bash
# Install Dmon's NVIDIA GPU runtime-power helper and its Polkit rule.
set -euo pipefail
(( EUID == 0 )) || { echo "Run as root: sudo bash $0" >&2; exit 1; }
REPO="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH=/usr/sbin:/usr/bin

helpers="$("$REPO/rust/dmon-root/build.sh")"
helper=/usr/local/libexec/dmon-gpu-control
policy=/usr/share/polkit-1/actions/org.dmon.gpu-control.policy
daemon=/usr/local/bin/graphite-powerd
override=/etc/systemd/system/graphite-powerd.service.d/50-dmon-gpu-idle.conf

files=("$helper" "$policy" "$override")
if [[ -x $daemon ]] && systemctl cat graphite-powerd.service >/dev/null 2>&1; then
  files+=("$daemon")
fi
systemd_changed=0

umask 077
install -d -m700 /var/lib/dmon
backup="$(mktemp -d /var/lib/dmon/gpu-control-backup.XXXXXXXX)"
for path in "${files[@]}"; do
  if [[ -e $path || -L $path ]]; then
    cp -a --parents -- "$path" "$backup"
  fi
done

rollback() {
  trap - ERR
  for path in "${files[@]}"; do
    if [[ -e $backup$path || -L $backup$path ]]; then
      cp -a -- "$backup$path" "$path"
    else
      rm -f -- "$path"
    fi
  done
  if (( systemd_changed )); then
    systemctl daemon-reload
    systemctl restart graphite-powerd.service || true
  fi
  echo "Installation failed. Restored files from $backup" >&2
  exit 1
}
trap rollback ERR

install -Dm755 "$helpers/dmon-gpu-control" "$helper"
install -Dm644 "$REPO/nvidia/org.dmon.gpu-control.policy" "$policy"
if [[ -x $daemon ]] && systemctl cat graphite-powerd.service >/dev/null 2>&1; then
  systemd_changed=1
  install -Dm755 "$helpers/graphite-powerd" "$daemon"
fi
if [[ -e $override ]]; then
  rm -f -- "$override"
  systemd_changed=1
fi
if (( systemd_changed )); then
  systemctl daemon-reload
  systemctl restart graphite-powerd.service || true
fi

echo "Dmon GPU control installed. HDMI audio and CoolerControl now follow the GPU sleep/wake action. Backup: $backup"
