#!/usr/bin/env bash
# Build Chrome's unpacked extension from the shared Dmon New Tab page.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}/dmon/browser"
cfg_home="${CHROME_CONFIG_HOME:-${XDG_CONFIG_HOME:-$HOME/.config}}"
dmon="${DMON:-$HOME/.local/bin/dmon}"
[[ -x $dmon ]] || dmon="$(command -v dmon)" || { echo "install the dmon command first" >&2; exit 1; }
extension="$data/chrome-newtab"
mkdir -p "$extension"

write_file() {
  local target="$1" stage
  stage="$(mktemp "${target}.XXXXXX")"
  if cat > "$stage" && chmod 0644 "$stage" && mv -f -- "$stage" "$target"; then
    return 0
  fi
  rm -f -- "$stage"
  return 1
}

install -m644 "$here/newtab/"{newtab.js,newtab.css} "$extension/"
install -m644 "$here/../assets/brand/png/mark/dmon-mark-48.png" "$extension/dmon-48.png"
install -m644 "$here/../assets/brand/png/mark/dmon-mark-128.png" "$extension/dmon-128.png"
install -m755 "$here/chrome/theme-host.sh" "$data/chrome-theme-host"
ln -sf "$dmon" "$data/dmon-browser-host"

# Match the extension ID for the public manifest key. The native host is available
# only to this extension and only returns Dmon's palette and the greeting.
key="$(jq -r '.key' "$here/chrome/manifest.json")"
digest="$(printf '%s' "$key" | base64 -d | sha256sum)"
id="$(printf '%s' "${digest:0:32}" | tr '0-9a-f' 'a-p')"
targets=()
for browser in google-chrome BraveSoftware/Brave-Browser chromium; do
  [[ -d "$cfg_home/$browser" ]] && targets+=("$cfg_home/$browser")
done
[[ ${#targets[@]} -eq 0 ]] && targets+=("$cfg_home/google-chrome")
for config in "${targets[@]}"; do
  mkdir -p "$config/NativeMessagingHosts"
  jq -n --arg path "$data/chrome-theme-host" --arg origin "chrome-extension://$id/" \
    '{name:"dmon_theme", description:"Dmon theme tokens", $path, type:"stdio", allowed_origins:[$origin]}' |
    write_file "$config/NativeMessagingHosts/dmon_theme.json"
done

# A local snapshot also makes the page usable directly before loading the
# extension. An active extension refreshes the colours from the native host.
tokens="${XDG_CONFIG_HOME:-$HOME/.config}/dmon/theme/tokens.json"
if [[ -r $tokens ]]; then
  jq -cres '.[0] | {name, mode, colors} | "globalThis.dmonLocalTheme = " + tojson + ";"' "$tokens" |
    write_file "$extension/local-theme.js"
else
  printf '%s\n' 'globalThis.dmonLocalTheme = null;' | write_file "$extension/local-theme.js"
fi
sed '/<script src="newtab.js">/i\  <script src="local-theme.js"></script>' "$here/newtab/newtab.html" |
  write_file "$extension/newtab.html"
install -m644 "$here/chrome/manifest.json" "$extension/manifest.json"
printf 'Chromium/Chrome/Brave extension folder: %s\n' "$extension"
printf '%s\n' 'In chrome://extensions or brave://extensions, turn on Developer mode and choose Load unpacked.'
