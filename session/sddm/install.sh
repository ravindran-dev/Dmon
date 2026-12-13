#!/usr/bin/env bash
# Install Dmon Gate and optionally select it using an SDDM drop-in.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
destination=/usr/share/sddm/themes/dmon-gate
dropin=/etc/sddm.conf.d/90-dmon-gate.conf
activate=false
options=()
for arg in "$@"; do
    if [[ $arg == --activate ]]; then activate=true; else options+=("$arg"); fi
done
(( EUID == 0 )) || { echo "Run with sudo." >&2; exit 1; }
command -v sddm-greeter-qt6 >/dev/null || { echo "SDDM's Qt 6 greeter is required." >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
"$here/../../rust/dmon-build/run.sh" greeter "$stage/theme" "${options[@]}"
if $activate && [[ -r /etc/sddm.conf ]]; then
    selected="$(awk '
        /^[[:space:]]*\[/ { theme = ($0 ~ /^[[:space:]]*\[Theme\][[:space:]]*$/) }
        theme && /^[[:space:]]*Current[[:space:]]*=/ { sub(/^[^=]*=[[:space:]]*/, ""); print }
    ' /etc/sddm.conf | tail -1)"
    if [[ -n $selected && $selected != dmon-gate ]]; then
        echo "The [Theme] Current setting in /etc/sddm.conf overrides all drop-ins." >&2
        echo "Set it to dmon-gate explicitly after installing the theme." >&2
        exit 1
    fi
fi

install -d -m700 /var/lib/dmon/sddm
backup="$(mktemp -d /var/lib/dmon/sddm/backup.XXXXXXXX)"
if [[ -d $destination ]]; then cp -a -- "$destination" "$backup/theme"; fi
if [[ -e $dropin ]]; then cp -a -- "$dropin" "$backup/dropin.conf"; fi

install -d -m755 "$destination"
for file in "$stage/theme/"*; do
    # Rename each file in place so a failed copy cannot truncate the old file.
    incoming="$(mktemp "$destination/.incoming.XXXXXXXX")"
    install -m644 "$file" "$incoming"
    mv -f -- "$incoming" "$destination/${file##*/}"
done
if $activate; then
    install -d -m755 /etc/sddm.conf.d
    printf '[Theme]\nCurrent=dmon-gate\n' > "$stage/dropin.conf"
    install -m644 "$stage/dropin.conf" "$dropin"
fi
echo "Dmon Gate installed for the next SDDM start. Backup: $backup"
