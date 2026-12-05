#!/usr/bin/env bash
# Replace the fast-boot UKI's single-point splash with the complete Dmon lockup.
# This only updates the embedded image and rebuilds the existing mkinitcpio UKI.
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "$(readlink -f "${BASH_SOURCE[0]}")")/.." && pwd)"
SOURCE="$ROOT/boot/plymouth/dmon/dmon-stub.bmp"
THEME=/usr/share/plymouth/themes/dmon
STAMP="$(date +%Y%m%d-%H%M%S)"
BACKUP="/var/lib/dmon/boot/stub-refresh-$STAMP"
YES=0
for arg in "$@"; do
  case "$arg" in
    --yes|-y) YES=1 ;;
    -h|--help) echo "Usage: sudo bash boot/update-boot-stub.sh [--yes]"; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

(( EUID == 0 )) || { echo "Run as root: sudo bash $0" >&2; exit 1; }
[[ -s $SOURCE && -d $THEME ]] || { echo "Build/install Dmon Awakening first." >&2; exit 1; }
[[ -s $ROOT/boot/plymouth/dmon/dmon.script ]] || { echo "Build the Plymouth theme first." >&2; exit 1; }
command -v mkinitcpio >/dev/null || { echo "mkinitcpio is required for the installed UKI." >&2; exit 1; }

PRESET=
for candidate in /etc/mkinitcpio.d/*.preset; do
  [[ -f $candidate ]] || continue
  if grep -qF "$THEME/dmon-stub.bmp" "$candidate"; then PRESET=$candidate; break; fi
done
[[ -n $PRESET ]] || { echo "No Dmon UKI stub is configured in an mkinitcpio preset." >&2; exit 1; }
UKI="$(sed -nE 's/^[[:space:]]*default_uki="?([^"[:space:]]+)"?.*/\1/p' "$PRESET" | head -1)"
[[ -n $UKI && -f $UKI ]] || { echo "Could not find the configured default UKI in $PRESET." >&2; exit 1; }

if (( ! YES )); then
  echo "This updates the Dmon UKI stub logo and rebuilds the configured kernel image."
  echo "Backups will be stored in $BACKUP."
  read -r -p "Continue? [y/N] " answer
  [[ $answer == [yY]* ]] || exit 1
fi

required="$(stat -c %s "$UKI")"
available="$(df -B1 --output=avail /var/lib/dmon 2>/dev/null | tail -1 | tr -d ' ')"
[[ $available =~ ^[0-9]+$ ]] || available="$(df -B1 --output=avail /var | tail -1 | tr -d ' ')"
(( available > required + 50000000 )) || { echo "Not enough space to safely back up $UKI." >&2; exit 1; }

mkdir -m700 -p "$BACKUP"
cp -a -- "$THEME/dmon-stub.bmp" "$BACKUP/dmon-stub.bmp"
cp -a -- "$THEME/dmon.script" "$BACKUP/dmon.script"
cp -a -- "$UKI" "$BACKUP/$(basename "$UKI")"
install -m644 -- "$SOURCE" "$THEME/dmon-stub.bmp"
install -m644 -- "$ROOT/boot/plymouth/dmon/dmon.script" "$THEME/dmon.script"
sed -i 's/^stub = 0;/stub = 1;/' "$THEME/dmon.script"
if ! mkinitcpio -P; then
  install -m644 -- "$BACKUP/dmon-stub.bmp" "$THEME/dmon-stub.bmp"
  install -m644 -- "$BACKUP/dmon.script" "$THEME/dmon.script"
  cp -a -- "$BACKUP/$(basename "$UKI")" "$UKI"
  echo "UKI rebuild failed; restored the previous stub and kernel image." >&2
  exit 1
fi
[[ -s $UKI ]] || { echo "The rebuilt UKI is missing: $UKI" >&2; exit 1; }
contents="$(lsinitcpio -l "$UKI" 2>/dev/null || true)"
for required_entry in i915.ko plymouthd themes/dmon/dmon.script; do
  [[ $contents == *"$required_entry"* ]] || {
    install -m644 -- "$BACKUP/dmon-stub.bmp" "$THEME/dmon-stub.bmp"
    install -m644 -- "$BACKUP/dmon.script" "$THEME/dmon.script"
    cp -a -- "$BACKUP/$(basename "$UKI")" "$UKI"
    echo "Rebuilt UKI is missing $required_entry; restored the previous boot image." >&2
    exit 1
  }
done
if ! grep -q '^stub = 1;' "$THEME/dmon.script"; then
  install -m644 -- "$BACKUP/dmon-stub.bmp" "$THEME/dmon-stub.bmp"
  install -m644 -- "$BACKUP/dmon.script" "$THEME/dmon.script"
  cp -a -- "$BACKUP/$(basename "$UKI")" "$UKI"
  echo "Fast-boot lockup transition is missing; restored the previous boot image." >&2
  exit 1
fi
echo "Dmon UKI stub now shows the full logo. Previous image: $BACKUP"
