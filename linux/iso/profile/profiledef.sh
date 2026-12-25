#!/usr/bin/env bash
# shellcheck disable=SC2034
# Dmon Linux live/installer ISO. Derived from the archiso releng profile:
# linux/build/build-iso.sh copies releng from the installed archiso package,
# removes what Dmon does not ship, then overlays this directory.
iso_name="dmon-linux"
iso_label="DMON_$(date --date="@${SOURCE_DATE_EPOCH:-$(date +%s)}" +%Y%m)"
iso_publisher="Dmon Linux <https://github.com/ravindran-dev/Dmon>"
iso_application="Dmon Linux Live / Installer (based on Arch Linux)"
# DMON_ISO_VERSION names a second image of the same day
iso_version="${DMON_ISO_VERSION:-$(date --date="@${SOURCE_DATE_EPOCH:-$(date +%s)}" +%Y.%m.%d)}"
install_dir="dmon"
buildmodes=('iso')
bootmodes=('bios.syslinux' 'uefi.grub')
pacman_conf="pacman.conf"
airootfs_image_type="squashfs"
airootfs_image_tool_options=('-comp' 'zstd' '-Xcompression-level' '9' '-b' '1M' '-processors' "$(nproc)")
file_permissions=(
  ["/etc/shadow"]="0:0:400"
  ["/etc/sudoers.d/10-dmon-live"]="0:0:440"
  ["/root"]="0:0:750"
  ["/usr/local/bin/dmon-live-setup"]="0:0:755"
  ["/usr/local/bin/dmon-live-autostart"]="0:0:755"
  ["/usr/local/bin/dmon-test-hook"]="0:0:755"
)
