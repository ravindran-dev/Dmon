#!/usr/bin/env bash
# Install the Dmon New Tab pieces that need no root: the helper (a link to the
# dmon command) and its Firefox native-messaging manifests, plus the packed
# extension. Firefox only runs an unsigned extension from its application
# directory, so the last step (printed at the end) needs one sudo command.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}/dmon/browser"
dmon="${DMON:-$HOME/.local/bin/dmon}"
[[ -x $dmon ]] || dmon="$(command -v dmon)" || { echo "install the dmon command first: ./install-dmon.sh" >&2; exit 1; }
mkdir -p "$data"
rm -f "$data/dmon-theme-host.py" "$data/dmon-download-host.py"   # before the Rust version
ln -sf "$dmon" "$data/dmon-browser-host"
"$dmon" pack-extension "$here/newtab" "$data/dmon-newtab.xpi" >/dev/null
manifest() { # name, description
  jq -n --arg name "$1" --arg about "$2" --arg path "$data/dmon-browser-host" \
    '{name: $name, description: $about, path: $path, type: "stdio", allowed_extensions: ["dmon-newtab@dmon.local"]}'
}
for d in "$HOME/.mozilla/native-messaging-hosts" "${XDG_CONFIG_HOME:-$HOME/.config}/mozilla/native-messaging-hosts"; do
  mkdir -p "$d"
  manifest dmon_theme "Dmon theme tokens for the Dmon New Tab extension" > "$d/dmon_theme.json"
  manifest dmon_download_progress "Dmon Firefox download progress" > "$d/dmon_download_progress.json"
done
echo "helper + native-messaging manifests installed."
echo "To enable the page in Firefox (once, needs root because the add-on is unsigned):"
echo "  sudo install -Dm644 $data/dmon-newtab.xpi /usr/lib/firefox/browser/extensions/dmon-newtab@dmon.local.xpi"
echo "then restart Firefox and enable 'Dmon New Tab' in about:addons."

cfg_home="${CHROME_CONFIG_HOME:-${XDG_CONFIG_HOME:-$HOME/.config}}"
if [[ -d $cfg_home/google-chrome || -d $cfg_home/BraveSoftware/Brave-Browser || -d $cfg_home/chromium || -d $data/chrome-newtab ]]; then
  DMON="$dmon" bash "$here/install-chrome.sh"
fi
