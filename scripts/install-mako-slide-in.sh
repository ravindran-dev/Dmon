#!/usr/bin/env bash
# Build the Dmon notification banners against the matching upstream release.
set -euo pipefail
script_dir=$(cd -- "$(dirname -- "$0")" && pwd)
build_dir=$(mktemp -d)
trap 'rm -rf -- "$build_dir"' EXIT

git clone --quiet --depth 1 --branch v1.11.0 https://github.com/emersion/mako.git "$build_dir/source"
test "$(git -C "$build_dir/source" rev-parse HEAD)" = 91c6b799855762ad1eb8b4498967c270a339be0c
git -C "$build_dir/source" apply --whitespace=error "$script_dir/mako-slide-in.patch"
git -C "$build_dir/source" apply --whitespace=error "$script_dir/mako-close-button.patch"
meson setup --buildtype=release -Dsd-bus-provider=libsystemd "$build_dir/build" "$build_dir/source"
meson compile -C "$build_dir/build" mako

bin_dir="$HOME/.local/libexec/dmon"
install -d "$bin_dir"
incoming="$(mktemp "$bin_dir/.mako.XXXXXXXX")"
install -m755 "$build_dir/build/mako" "$incoming"
mv -f -- "$incoming" "$bin_dir/mako"
unit_dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/mako.service.d
install -d "$unit_dir"
cat > "$unit_dir/dmon-slide-in.conf" <<'UNIT'
[Service]
ExecStart=
ExecStart=%h/.local/libexec/dmon/mako
UNIT
if systemctl --user show-environment >/dev/null 2>&1; then
    systemctl --user daemon-reload
fi
