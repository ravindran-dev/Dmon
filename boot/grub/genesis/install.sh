#!/usr/bin/env bash
# Activate a built Genesis theme on an existing GRUB installation.
set -euo pipefail
export PATH=/usr/sbin:/usr/bin:/sbin:/bin

usage() {
    echo "Usage: sudo bash $0 BUILT_THEME [--config /boot/grub/grub.cfg] [--timeout SECONDS] [--gfxmode MODES] [--yes]"
}
[[ $# -ge 1 ]] || { usage; exit 2; }
source_theme="$(realpath -e -- "$1")"
shift
config=
timeout_value=
gfxmode_value=
yes=false
while (( $# )); do
    case $1 in
        --config) [[ $# -ge 2 ]] || { usage; exit 2; }; config=$2; shift ;;
        --timeout) [[ ${2-} =~ ^[1-9][0-9]{0,2}$ ]] || { usage; exit 2; }; timeout_value=$2; shift ;;
        --gfxmode) [[ ${2-} =~ ^[0-9]+x[0-9]+(,[0-9]+x[0-9]+)*(,auto)?$ ]] || { usage; exit 2; }; gfxmode_value=$2; shift ;;
        --yes) yes=true ;;
        *) usage; exit 2 ;;
    esac
    shift
done
(( EUID == 0 )) || { echo "Administrator authorization is required." >&2; exit 1; }
for cmd in grub-mkconfig grub-script-check grub-probe findmnt flock mountpoint; do
    command -v "$cmd" >/dev/null || { echo "Missing dependency: $cmd" >&2; exit 1; }
done
if [[ -z $config ]]; then
    found=()
    for path in /boot/grub/grub.cfg /boot/grub2/grub.cfg; do
        [[ ! -s $path ]] || found+=("$path")
    done
    (( ${#found[@]} == 1 )) || { echo "Specify the canonical GRUB configuration with --config." >&2; exit 1; }
    config=${found[0]}
fi
config="$(realpath -e -- "$config")"
[[ $config =~ ^/boot/[-a-zA-Z0-9_./]+/grub\.cfg$ && -s $config ]] ||
    { echo "Expected an existing canonical GRUB config below /boot." >&2; exit 1; }
if findmnt --fstab --mountpoint /boot >/dev/null && ! mountpoint -q /boot; then
    echo "Mount the configured /boot filesystem first." >&2
    exit 1
fi
if ! grep -q '^### BEGIN /etc/grub.d/00_header ###$' "$config"; then
    echo "This file is not an existing grub-mkconfig configuration." >&2
    exit 1
fi
if ! grep -Eq 'for .*default/grub\.d/' "$(command -v grub-mkconfig)"; then
    echo "This grub-mkconfig does not support /etc/default/grub.d drop-ins." >&2
    exit 1
fi
if [[ -n $(find "$source_theme" -mindepth 1 ! -type d ! -type f -print -quit) ]]; then
    echo "The built theme must contain only regular files and directories." >&2
    exit 1
fi
build="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)/rust/dmon-build/run.sh"
"$build" genesis-check "$source_theme"
root="${config%/*}/themes"
dropin=/etc/default/grub.d/90-dmon-genesis.cfg
fs="$(findmnt -n -o SOURCE,FSTYPE -T "$config")"
firmware=BIOS
[[ ! -d /sys/firmware/efi ]] || firmware=UEFI
echo "GRUB configuration $config on $fs ($firmware)"
echo "Install Dmon Genesis, back up existing GRUB files, and activate the theme?"
if ! $yes; then
    read -r -p "Proceed? [y/N] " answer
    [[ $answer == [yY] || $answer == [yY][eE][sS] ]] || exit 1
fi

install -d -m700 /var/lib/dmon/grub
exec 9>/var/lib/dmon/grub/install.lock
flock -n 9
backup="$(mktemp -d /var/lib/dmon/grub/backup.XXXXXXXX)"
cp -p -- "$config" "$backup/grub.cfg"
printf '%s\n' "$config" > "$backup/config-path"
if [[ -e $dropin ]]; then cp -p -- "$dropin" "$backup/dropin.cfg"; fi
install -d "$root"
# A fresh directory keeps any already running configuration and old theme intact.
destination="$(mktemp -d "$root/dmon-genesis.XXXXXXXX")"
printf '%s\n' "$destination" > "$backup/theme-path"
update="$(mktemp "${config%/*}/.genesis-config.XXXXXXXX")"
activated=false
cleanup() {
    rm -f -- "$update" "$update.new"
    if ! $activated; then
        if [[ -f $backup/dropin.cfg ]]; then
            install -Dm644 "$backup/dropin.cfg" "$dropin"
        else
            rm -f -- "$dropin"
        fi
        rm -rf -- "$destination"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
cp -R -- "$source_theme/." "$destination/"
grub-probe --target=fs "$destination/theme.txt" >/dev/null
install -d /etc/default/grub.d
{
    printf 'GRUB_THEME="%s/theme.txt"\n' "$destination"
    if [[ -n $timeout_value ]]; then printf 'GRUB_TIMEOUT=%s\n' "$timeout_value"; fi
    if [[ -n $gfxmode_value ]]; then printf 'GRUB_GFXMODE="%s"\n' "$gfxmode_value"; fi
} > "$backup/new-dropin.cfg"
install -m644 "$backup/new-dropin.cfg" "$dropin"

# Confirm the distribution's own generator can load the theme. A kernel
# update or os-prober change may alter generated entries since the last boot.
# Use the known-good config as the base so entries, root searches and saved
# selections survive, then apply appearance and any explicit overrides.
grub-mkconfig -o "$backup/generated.cfg"
grub-script-check "$backup/generated.cfg"
"$build" genesis-config "$backup/grub.cfg" "$backup/generated.cfg" "$update" "$destination/theme.txt" "$timeout_value" "$gfxmode_value"
grub-script-check "$update"
mv -f -- "$update" "$config"
activated=true
echo "Dmon Genesis is configured. Rollback backup: $backup"
