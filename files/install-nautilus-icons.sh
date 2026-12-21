#!/bin/sh
set -eu

source_dir=$(CDPATH= cd -- "$(dirname -- "$0")/nautilus-icons" && pwd)
themes_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons"

for theme in "$themes_dir/WhiteSur-light" "$themes_dir/WhiteSur-dark"; do
    [ -f "$theme/index.theme" ] || continue

    for icon in user-home document-open-recent starred user-trash user-trash-full; do
        install -Dm644 "$source_dir/$icon-symbolic.svg" "$theme/places/symbolic/$icon-symbolic.svg"
    done
    for icon in user-trash user-trash-full; do
        bitmap="$icon-symbolic.symbolic.png"
        install -Dm644 "$source_dir/$bitmap" "$theme/places/symbolic/$bitmap"
    done
    # WhiteSur provides these names in actions as well as places.
    for icon in document-open-recent starred network-computer; do
        install -Dm644 "$source_dir/$icon-symbolic.svg" "$theme/actions/symbolic/$icon-symbolic.svg"
    done
    for icon in drive-harddisk drive-harddisk-solidstate; do
        install -Dm644 "$source_dir/drive-harddisk-symbolic.svg" "$theme/devices/symbolic/$icon-symbolic.svg"
    done

    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -f -t "$theme"
    fi
done

gtk_dir="${XDG_CONFIG_HOME:-$HOME/.config}/gtk-4.0"
install -Dm644 "$source_dir/sidebar.css" "$gtk_dir/dmon-nautilus-sidebar.css"

stylesheet=$(realpath -m -- "$gtk_dir/gtk.css")
import='@import url("dmon-nautilus-sidebar.css");'
if ! grep -Fxq "$import" "$stylesheet" 2>/dev/null; then
    stage=$(mktemp "$(dirname -- "$stylesheet")/.dmon-gtk.XXXXXX")
    trap 'rm -f -- "$stage"' EXIT
    printf '%s\n' "$import" > "$stage"
    if [ -f "$stylesheet" ]; then
        cat -- "$stylesheet" >> "$stage"
        chmod --reference="$stylesheet" "$stage"
    else
        chmod 644 "$stage"
    fi
    mv -f -- "$stage" "$stylesheet"
fi
