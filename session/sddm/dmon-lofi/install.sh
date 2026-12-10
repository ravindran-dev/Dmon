#!/usr/bin/env bash
# Install the Dmon Lofi greeter and select it.
# Usage: sudo bash session/sddm/dmon-lofi/install.sh [wallpaper.png]
set -euo pipefail
(( EUID == 0 )) || { echo "Run with sudo." >&2; exit 1; }

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
home="$(getent passwd "${SUDO_USER:-root}" | cut -d: -f6)"
wallpaper="${1:-$home/Pictures/wallpapers/Lofi-Desktop-Man-Studying.png}"
[[ -f $wallpaper ]] || { echo "Wallpaper not found: $wallpaper" >&2; exit 1; }

destination=/usr/share/sddm/themes/dmon-lofi
install -d -m755 "$destination"
install -m644 "$here"/{Main.qml,Petals.qml,metadata.desktop,theme.conf,Orbitron.ttf,Orbitron-OFL.txt} "$destination/"
# The greeter user cannot read your home folder, so the theme keeps its own copy.
install -m644 "$wallpaper" "$destination/wallpaper.png"

# [Theme] Current in /etc/sddm.conf overrides every drop-in, so change it there.
if grep -q '^Current=' /etc/sddm.conf 2>/dev/null; then
    previous="$(sed -n 's/^Current=//p' /etc/sddm.conf | tail -1)"
    cp -a /etc/sddm.conf /etc/sddm.conf.before-dmon-lofi
    sed -i 's/^Current=.*/Current=dmon-lofi/' /etc/sddm.conf
    echo "Previous theme was '$previous'. To go back:"
    echo "  sudo sed -i 's/^Current=.*/Current=$previous/' /etc/sddm.conf"
else
    install -d -m755 /etc/sddm.conf.d
    printf '[Theme]\nCurrent=dmon-lofi\n' > /etc/sddm.conf.d/95-dmon-lofi.conf
    echo "To go back: sudo rm /etc/sddm.conf.d/95-dmon-lofi.conf"
fi
echo "Dmon Lofi installed. It appears at the next login screen."
