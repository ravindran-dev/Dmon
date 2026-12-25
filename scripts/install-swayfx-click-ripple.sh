#!/usr/bin/env bash
# Build Dmon's SwayFX 0.6.1: click ripple, window dragging, its cursor and smooth motion.
set -euo pipefail
scripts="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
packages="$scripts/../linux/packages/swayfx"
destination="$HOME/.local/libexec/dmon/click-ripple/sway"
commit=98429c6f98f77b08b10e8cedd780966a4fe446fc

work="$(mktemp -d --tmpdir dmon-swayfx-XXXXXXXX)"
trap 'rm -rf -- "$work"' EXIT
git clone --quiet --depth 1 --branch 0.6.1 https://github.com/wlrfx/swayfx.git "$work/upstream"
[[ $(git -C "$work/upstream" rev-parse HEAD) == "$commit" ]] ||
  { echo "The upstream SwayFX 0.6.1 tag does not match the expected commit." >&2; exit 1; }

mkdir "$work/source"
git -C "$work/upstream" archive HEAD | tar -x -C "$work/source"
git -C "$work/source" apply --whitespace=error \
  "$scripts/swayfx-click-ripple.patch" "$packages/dmon-workspace-drop.patch" \
  "$packages/dmon-drag-style.patch" "$packages/dmon-motion.patch" \
  "$packages/dmon-drag-cursor.patch" "$packages/dmon-snap-resize.patch"
meson setup --prefix=/usr --sysconfdir=/etc --buildtype=release --wrap-mode=nodownload \
  -Dsd-bus-provider=libsystemd -Dman-pages=disabled -Dwerror=false "$work/build" "$work/source"
meson compile -C "$work/build" -j 4 sway
"$work/build/sway/sway" --version

# replaced in one step, so a running session keeps its own file
mkdir -p "${destination%/*}"
incoming="$(mktemp "${destination%/*}/.sway.XXXXXXXX")"
trap 'rm -rf -- "$work" "$incoming"' EXIT
install -m755 "$work/build/sway/sway" "$incoming"
mv -f -- "$incoming" "$destination"
echo "Installed $destination. The updated Dmon SwayFX session loads it at sign-in."
