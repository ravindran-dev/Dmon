#!/usr/bin/env bash
# Restore the exact pre-install GRUB configuration and prior theme drop-in.
set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
(( EUID == 0 && $# == 1 )) ||
    { echo "Usage: sudo bash $0 /var/lib/dmon/grub/backup.ID" >&2; exit 2; }
backup="$(realpath -e -- "$1")"
[[ $backup =~ ^/var/lib/dmon/grub/backup\.[[:alnum:]]+$ && -s $backup/grub.cfg ]] || exit 2
exec 9>/var/lib/dmon/grub/install.lock
flock -n 9
read -r config < "$backup/config-path"
read -r destination < "$backup/theme-path"
[[ $config =~ ^/boot/[-a-zA-Z0-9_./]+/grub\.cfg$ && -s $config ]] || exit 2
[[ $destination == "${config%/*}/themes/dmon-genesis."* ]] || exit 2
dropin=/etc/default/grub.d/90-dmon-genesis.cfg
if ! cmp -s -- "$dropin" "$backup/new-dropin.cfg"; then
    echo "This backup does not match the currently active Genesis installation." >&2
    exit 1
fi
read -r -p "Restore the GRUB configuration from $backup? [y/N] " answer
[[ $answer == [yY] || $answer == [yY][eE][sS] ]] || exit 1
grub-script-check "$backup/grub.cfg"
update="$(mktemp "${config%/*}/.genesis-restore.XXXXXXXX")"
trap 'rm -f -- "$update"' EXIT
cp -p -- "$backup/grub.cfg" "$update"
mv -f -- "$update" "$config"
if [[ -f $backup/dropin.cfg ]]; then
    install -Dm644 "$backup/dropin.cfg" "$dropin"
else
    rm -f -- "$dropin"
fi
if ! grep -Fq "${destination##*/}" "$config"; then rm -rf -- "$destination"; fi
echo "Previous GRUB configuration restored."
