#!/usr/bin/env bash
# Use the desktop's Dmon cursor on the SDDM login screen.
#   sudo bash session/sddm/install-cursor.sh            install, or refresh after a theme change
#   sudo bash session/sddm/install-cursor.sh --remove   back to the stock cursor
set -euo pipefail
(( EUID == 0 )) || { echo "Run with sudo." >&2; exit 1; }

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
theme=/usr/share/icons/Dmon
dropin=/etc/sddm.conf.d/20-dmon-cursor.conf
settings=/etc/dmon/sddm/kcminputrc
wrapper=/usr/local/bin/sddm-kwin-igpu

if [[ ${1:-} == --remove ]]; then
  rm -rf -- "$theme"
  rm -f -- "$dropin" "$settings"
  echo "Dmon cursor removed from the login screen."
  exit 0
fi

user="${SUDO_USER:-}"
[[ -n $user && $user != root ]] || { echo "Run with sudo from your own account." >&2; exit 1; }
home="$(getent passwd "$user" | cut -d: -f6)"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
# Read the files as the user, so a link in the home folder cannot expose a file only root can read.
runuser -u "$user" -- tar -C "$home/.local/share/icons/Dmon" -cf - cursors index.theme |
  tar -C "$stage" --no-same-owner --no-same-permissions -xf -
[[ -f $stage/cursors/default && ! -L $stage/cursors/default ]] ||
  { echo "No Dmon cursor found. Run: dmon reload" >&2; exit 1; }
# Only plain files and links to a neighbour belong in a cursor theme.
if [[ -n "$(find "$stage" -mindepth 1 ! -type d ! -type f ! -type l -print -quit)" ||
      -n "$(find "$stage" -type l -lname '*/*' -print -quit)" ]]; then
  echo "The Dmon cursor folder holds unexpected files; nothing was installed." >&2
  exit 1
fi
chown -R root:root "$stage"
chmod -R u=rwX,go=rX "$stage"

rm -rf -- "$theme.new"
cp -a -- "$stage" "$theme.new"
rm -rf -- "$theme"
mv -- "$theme.new" "$theme"

install -d -m755 /etc/sddm.conf.d /etc/dmon/sddm
printf '[Theme]\nCursorTheme=Dmon\nCursorSize=24\n' > "$dropin"
printf '[Mouse]\ncursorTheme=Dmon\ncursorSize=24\n' > "$settings"
chmod 644 "$dropin" "$settings"
if [[ -e $wrapper ]]; then install -m755 "$here/sddm-kwin-igpu" "$wrapper"; fi
echo "Dmon cursor installed. It appears at the next login screen."
