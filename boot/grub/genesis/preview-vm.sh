#!/usr/bin/env bash
# Boot a disposable OVMF guest containing the theme and demonstration entries.
set -euo pipefail
[[ $# -ge 2 ]] || { echo "Usage: $0 BUILT_THEME_DIR WORK_DIR [GFXMODE] [extra QEMU arguments...]" >&2; exit 2; }
theme="$(realpath "$1")"
work="$(realpath -m "$2")"
mode="${3:-1280x720}"
shift "$(( $# >= 3 ? 3 : 2 ))"
[[ $mode =~ ^[0-9]+x[0-9]+$ && -s $theme/theme.txt ]] || exit 2
mkdir -p "$work/esp/EFI/BOOT"
firmware="${OVMF_DIR:-/usr/share/edk2/x64}"
[[ -s $firmware/OVMF_CODE.4m.fd && -s $firmware/OVMF_VARS.4m.fd ]] || { echo "Set OVMF_DIR to the installed OVMF firmware directory." >&2; exit 1; }

cat > "$work/grub.cfg" <<CFG
insmod all_video
insmod gfxterm
insmod gfxmenu
insmod jpeg
insmod png
loadfont /boot/grub/fonts/unicode.pf2
loadfont /genesis/inter-menu.pf2
loadfont /genesis/inter-small.pf2
set gfxmode=$mode,1024x768,auto
terminal_output gfxterm
set theme=/genesis/theme.txt
export theme
set timeout_style=menu
set timeout=20
set default=0

menuentry 'Arch Linux' --class arch --class linux { echo 'VM selected Arch Linux'; sleep 10; }
menuentry 'Windows Boot Manager' --class windows { echo 'VM selected Windows'; sleep 10; }
submenu 'Advanced options for Arch Linux' --class advanced {
    menuentry 'Arch Linux (fallback initramfs)' --class arch --class recovery { echo 'VM selected recovery'; sleep 10; }
}
menuentry 'Arch Linux (before Dmon fast boot)' --class rescue { echo 'VM selected previous image'; sleep 10; }
menuentry 'UEFI Firmware Settings' --class uefi { fwsetup; }
menuentry 'Other installed operating system' --class os { echo 'VM selected generic entry'; sleep 10; }
CFG
grub-script-check "$work/grub.cfg"
payload=("boot/grub/grub.cfg=$work/grub.cfg")
while IFS= read -r -d '' source; do
    payload+=("genesis/${source#"$theme/"}=$source")
done < <(find "$theme" -type f -print0)
grub-mkstandalone -O x86_64-efi -o "$work/esp/EFI/BOOT/BOOTX64.EFI" "${payload[@]}"
cp "$firmware/OVMF_VARS.4m.fd" "$work/vars.fd"
exec qemu-system-x86_64 -machine q35,accel=kvm:tcg -m 384 -net none -vga std \
    -drive "if=pflash,format=raw,readonly=on,file=$firmware/OVMF_CODE.4m.fd" \
    -drive "if=pflash,format=raw,file=$work/vars.fd" \
    -drive "format=raw,file=fat:rw:$work/esp" "$@"
