#!/usr/bin/env bash
# GRAPHITE system-level battery tuning installer (run once with sudo).
# - Disables Intel Turbo Boost + enables PCIe ASPM powersupersave on battery
# - Enables runtime PM across PCI/USB/I2C/NVMe devices
# - Moves SDDM greeter to Intel-only kwin_wayland so root Xorg stops holding
#   the NVIDIA RTX 4050 awake (~4 W idle savings)
set -euo pipefail

if ((EUID != 0)); then
  echo "Run as root: sudo $0" >&2
  exit 1
fi

cat <<'EOF' > /etc/udev/rules.d/99-graphite-power.rules
# Enable runtime PM on PCI/I2C/NVMe devices
ACTION=="add", SUBSYSTEM=="pci", ATTR{power/control}="auto"
ACTION=="add", SUBSYSTEM=="i2c", ATTR{power/control}="auto"

# Battery vs AC power-saving tuning (Intel Turbo + PCIe ASPM + dirty writeback)
SUBSYSTEM=="power_supply", ATTR{online}=="0", RUN+="/bin/sh -c 'echo 1 > /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || true; echo powersupersave > /sys/module/pcie_aspm/parameters/policy 2>/dev/null || true; sysctl -w vm.dirty_writeback_centisecs=1500 >/dev/null 2>&1 || true'"
SUBSYSTEM=="power_supply", ATTR{online}=="1", RUN+="/bin/sh -c 'echo 0 > /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || true; echo default > /sys/module/pcie_aspm/parameters/policy 2>/dev/null || true; sysctl -w vm.dirty_writeback_centisecs=500 >/dev/null 2>&1 || true'"
EOF

if command -v kwin_wayland >/dev/null 2>&1; then
  cat <<'EOF' > /usr/local/bin/sddm-kwin-igpu
#!/bin/sh
igpu="$(readlink -f /dev/dri/by-path/pci-0000:00:02.0-card 2>/dev/null)"
[ -n "$igpu" ] && export KWIN_DRM_DEVICES="$igpu"
exec kwin_wayland "$@"
EOF
  chmod 755 /usr/local/bin/sddm-kwin-igpu

  mkdir -p /etc/sddm.conf.d
  cat <<'EOF' > /etc/sddm.conf.d/10-wayland-greeter.conf
[General]
DisplayServer=wayland
GreeterEnvironment=QT_WAYLAND_DISABLE_WINDOWDECORATION=1

[Wayland]
CompositorCommand=/usr/local/bin/sddm-kwin-igpu --drm --no-lockscreen --no-global-shortcuts --locale1
EOF
fi

udevadm control --reload-rules
udevadm trigger --subsystem-match=power_supply --subsystem-match=pci

echo "Installed /etc/udev/rules.d/99-graphite-power.rules and SDDM Wayland iGPU greeter."
echo "Reboot (or restart sddm) to free the NVIDIA dGPU from root Xorg."
