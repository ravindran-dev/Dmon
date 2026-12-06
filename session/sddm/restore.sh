#!/usr/bin/env bash
# Restore the previous installed Dmon Gate files and selection drop-in.
set -euo pipefail

(( EUID == 0 )) || { echo "Run with sudo." >&2; exit 1; }
(( $# == 1 )) || { echo "Usage: sudo bash session/sddm/restore.sh /var/lib/dmon/sddm/backup.ID" >&2; exit 2; }
backup="$(realpath -e -- "$1")"
[[ $backup == /var/lib/dmon/sddm/backup.* && ${backup##*/} =~ ^backup\.[[:alnum:]]+$ && -d $backup ]] ||
    { echo "Choose a Dmon Gate installer backup." >&2; exit 1; }
destination=/usr/share/sddm/themes/dmon-gate
dropin=/etc/sddm.conf.d/90-dmon-gate.conf

if [[ ! -d $backup/theme ]] && awk '
    /^[[:space:]]*\[/ { theme = ($0 ~ /^[[:space:]]*\[Theme\][[:space:]]*$/) }
    theme && /^[[:space:]]*Current[[:space:]]*=[[:space:]]*dmon-gate[[:space:]]*$/ { found = 1 }
    END { exit !found }
' /etc/sddm.conf 2>/dev/null; then
    echo "Select another greeter in /etc/sddm.conf before removing Dmon Gate." >&2
    exit 1
fi
saved="$(mktemp -d /var/lib/dmon/sddm/backup.XXXXXXXX)"
if [[ -d $destination ]]; then mv -- "$destination" "$saved/theme"; fi
if [[ -e $dropin ]]; then cp -a -- "$dropin" "$saved/dropin.conf"; fi
if [[ -d $backup/theme ]]; then cp -a -- "$backup/theme" "$destination"; fi
if [[ -f $backup/dropin.conf ]]; then
    install -Dm644 "$backup/dropin.conf" "$dropin"
else
    rm -f -- "$dropin"
fi
echo "Previous Dmon Gate state restored. Replaced files saved in $saved"
