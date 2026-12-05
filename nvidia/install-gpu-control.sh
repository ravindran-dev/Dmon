#!/usr/bin/bash
# Install only the NVIDIA panel helper and the Dmon HDA idle policy.
set -euo pipefail
(( EUID == 0 )) || { echo "Run as root: sudo bash $0" >&2; exit 1; }
REPO="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH=/usr/sbin:/usr/bin

helper=/usr/local/libexec/dmon-gpu-control
policy=/usr/share/polkit-1/actions/org.dmon.gpu-control.policy
daemon=/usr/local/bin/graphite-powerd
override=/etc/systemd/system/graphite-powerd.service.d/50-dmon-gpu-idle.conf

files=("$helper" "$policy")
if [[ -x $daemon ]] && systemctl cat graphite-powerd.service >/dev/null 2>&1; then
  files+=("$daemon" "$override")
fi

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
  if (( ${#files[@]} > 2 )); then
    systemctl daemon-reload
    systemctl restart graphite-powerd.service || true
  fi
  echo "Installation failed. Restored files from $backup" >&2
  exit 1
}
trap rollback ERR

install -Dm755 "$REPO/nvidia/dmon-gpu-control" "$helper"
install -Dm644 "$REPO/nvidia/org.dmon.gpu-control.policy" "$policy"
if (( ${#files[@]} > 2 )); then
  install -Dm755 "$REPO/system/graphite-powerd" "$daemon"
  install -d -m755 "$(dirname -- "$override")"
  install -m644 /dev/stdin "$override" <<'EOF'
[Service]
Environment=DMON_GPU_IDLE_AUDIO=1
EOF
  systemctl daemon-reload
  systemctl restart graphite-powerd.service
else
  echo "GPU control installed. HDMI audio power policy follows the host's driver settings."
fi

echo "Dmon GPU control installed. Backup: $backup"
