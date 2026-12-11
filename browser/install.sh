#!/usr/bin/env bash
# Install the Dmon New Tab pieces that need no root: the theme helper and its
# Firefox native-messaging manifests, plus the packed extension.
# Firefox only runs an unsigned extension from its application directory, so the
# last step (printed at the end) needs one sudo command.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}/dmon/browser"
install -Dm755 "$here/host/dmon-theme-host.py" "$data/dmon-theme-host.py"
install -Dm755 "$here/host/dmon-download-host.py" "$data/dmon-download-host.py"
install -Dm644 "$here/../core/lib/dmon_progress.py" "$data/../lib/dmon_progress.py"
python3 "$here/build.py" "$data/dmon-newtab.xpi" >/dev/null
manifest=$(cat <<JSON
{
  "name": "dmon_theme",
  "description": "Dmon theme tokens for the Dmon New Tab extension",
  "path": "$data/dmon-theme-host.py",
  "type": "stdio",
  "allowed_extensions": ["dmon-newtab@dmon.local"]
}
JSON
)
for d in "$HOME/.mozilla/native-messaging-hosts" "${XDG_CONFIG_HOME:-$HOME/.config}/mozilla/native-messaging-hosts"; do
  mkdir -p "$d"; printf '%s\n' "$manifest" > "$d/dmon_theme.json"
  python3 - "$data/dmon-download-host.py" > "$d/dmon_download_progress.json" <<'PY'
import json
import sys

print(json.dumps({"name": "dmon_download_progress", "description": "Dmon Firefox download progress",
                  "path": sys.argv[1], "type": "stdio", "allowed_extensions": ["dmon-newtab@dmon.local"]},
                 indent=2))
PY
done
echo "helper + native-messaging manifests installed."
echo "To enable the page in Firefox (once, needs root because the add-on is unsigned):"
echo "  sudo install -Dm644 $data/dmon-newtab.xpi /usr/lib/firefox/browser/extensions/dmon-newtab@dmon.local.xpi"
echo "then restart Firefox and enable 'Dmon New Tab' in about:addons."
