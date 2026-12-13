#!/usr/bin/env bash
# Dmon Awakening - install / uninstall the Dmon Plymouth boot splash.
#
#   sudo boot/install-boot-splash.sh              install (asks first)
#   sudo boot/install-boot-splash.sh --static     install the reduced-motion variant
#   sudo boot/install-boot-splash.sh --fast       also make the splash appear early (UKI +
#                                                 Intel display): slim boot image without the
#                                                 NVIDIA/nouveau drivers (they load a moment
#                                                 later), full Dmon logo drawn by the boot image,
#                                                 plymouth on the firmware framebuffer. Keeps
#                                                 the old image as a GRUB rescue entry
#   sudo boot/install-boot-splash.sh --uninstall  undo exactly what install changed
#   sudo boot/install-boot-splash.sh --dry-run    show the plan, change nothing
#   sudo boot/install-boot-splash.sh --preview[=boot|shutdown|reboot]
#                                                preview from a text console without rebooting
#   add --yes to skip the confirmation prompt
#
# What install changes, each file backed up to /var/lib/dmon/boot/<timestamp>/:
#   * installs the plymouth package if missing (pacman / dnf / apt)
#   * copies the theme to /usr/share/plymouth/themes/dmon and makes it default
#   * initramfs: adds the plymouth hook (mkinitcpio) or rebuilds (dracut,
#     update-initramfs), so the splash starts early
#   * kernel cmdline: adds "quiet splash" (+ quieter udev/systemd status) for
#     GRUB (/etc/default/grub), systemd-boot (loader entries) and Unified
#     Kernel Images (/etc/kernel/cmdline - a UKI ignores the loader's cmdline)
#   * UKI: drops the "--splash <bmp>" stub logo from the mkinitcpio preset so
#     nothing but Dmon Awakening is drawn between the boot menu and login
#   * plymouth-quit keeps the last splash frame (--retain-splash) until the
#     display manager paints: no text console flash before SDDM
# Everything it adds is recorded in /var/lib/dmon/boot/state so --uninstall
# removes only that, and restores the previous Plymouth theme.
set -euo pipefail

HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
SRC="$HERE/plymouth/dmon"
THEME_DIR=/usr/share/plymouth/themes/dmon
STATE_DIR=/var/lib/dmon/boot
STATE="$STATE_DIR/state"
STAMP="$(date +%Y%m%d-%H%M%S)"
WANT_ARGS=(quiet splash loglevel=3 rd.udev.log_level=3 systemd.show_status=auto vt.global_cursor_default=0)

mode=install preview_mode=boot static=0 dry=0 yes=0 force=0 fast=0
for a in "$@"; do
  case $a in
    --uninstall) mode=uninstall ;;
    --preview)   mode=preview ;;
    --preview=boot|--preview=shutdown|--preview=reboot) mode=preview; preview_mode="${a#*=}" ;;
    --static)    static=1 ;;
    --fast)      fast=1 ;;
    --dry-run|-n) dry=1 ;;
    --yes|-y)    yes=1 ;;
    --force)     force=1 ;;
    -h|--help)   sed -n '2,26p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $a" >&2; exit 2 ;;
  esac
done

say()  { printf '  \e[38;2;184;245;61m✓\e[0m %s\n' "$*"; }
note() { printf '  \e[2m·\e[0m %s\n' "$*"; }
die()  { printf 'dmon boot: %s\n' "$*" >&2; exit 1; }
do_()  { if ((dry)); then note "would run: $*"; else "$@"; fi; }

[[ $EUID -eq 0 || $dry -eq 1 ]] || die "needs root: sudo $0 $*"

# ------------------------------------------------------------------ detect
pm=none
command -v pacman >/dev/null && pm=pacman
command -v dnf >/dev/null && pm=dnf
command -v apt-get >/dev/null && pm=apt
initramfs=none
command -v mkinitcpio >/dev/null && initramfs=mkinitcpio
[[ $initramfs == none ]] && command -v dracut >/dev/null && initramfs=dracut
[[ $initramfs == none ]] && command -v update-initramfs >/dev/null && initramfs=update-initramfs
loader=none
[[ -f /etc/default/grub ]] && loader=grub
if [[ $loader == none ]] && command -v bootctl >/dev/null && bootctl is-installed >/dev/null 2>&1; then loader=systemd-boot; fi

# Unified Kernel Images: mkinitcpio presets with *_uki=, or kernel-install
# layout=uki. Their cmdline is baked in from /etc/kernel/cmdline.
uki=0
compgen -G "/etc/mkinitcpio.d/*.preset" >/dev/null && grep -qE '^[[:space:]]*[a-z]+_uki=' /etc/mkinitcpio.d/*.preset && uki=1
grep -qsE '^[[:space:]]*layout=uki' /etc/kernel/install.conf && uki=1
KCMD=/etc/kernel/cmdline
QUIT_DROPIN=/etc/systemd/system/plymouth-quit.service.d/dmon-retain-splash.conf
STUB_BMP="$THEME_DIR/dmon-stub.bmp"
RESCUE_GRUB=/etc/grub.d/41_dmon_rescue
MKCONF=/etc/mkinitcpio.conf

uki_path() { sed -nE 's/^[[:space:]]*default_uki="?([^"]+)"?.*/\1/p' /etc/mkinitcpio.d/*.preset | head -1; }
intel_gpu() { grep -qs 0x8086 /sys/class/drm/card*/device/vendor; }

# current UKI cmdline: /etc/kernel/cmdline, else the running kernel's (minus
# loader-only words) - what mkinitcpio would bake in by default
uki_cmdline() {
  if [[ -f $KCMD ]]; then tr '\n' ' ' < "$KCMD" | xargs
  else tr ' ' '\n' < /proc/cmdline | grep -vE '^(BOOT_IMAGE|initrd)=' | xargs; fi
}

grub_cfg() {
  for c in /boot/grub/grub.cfg /boot/grub2/grub.cfg; do [[ -f $c ]] && { echo "$c"; return; }; done
  echo /boot/grub/grub.cfg
}
rebuild_initramfs() {
  case $initramfs in
    mkinitcpio) do_ mkinitcpio -P ;;
    dracut) do_ dracut -f --regenerate-all ;;
    update-initramfs) do_ update-initramfs -u -k all ;;
    *) note "unknown initramfs tool - rebuild your initramfs yourself" ;;
  esac
}
rebuild_loader() {
  case $loader in
    grub)
      if command -v update-grub >/dev/null; then do_ update-grub
      elif command -v grub-mkconfig >/dev/null; then do_ grub-mkconfig -o "$(grub_cfg)"
      else do_ grub2-mkconfig -o "$(grub_cfg)"; fi ;;
    systemd-boot) : ;;   # entries are edited in place
  esac
}
backup() { # backup <file...>
  local f
  for f in "$@"; do
    [[ -e $f ]] || continue
    do_ install -Dm644 "$f" "$STATE_DIR/$STAMP$f"
  done
}
current_theme() { plymouth-set-default-theme 2>/dev/null || sed -n 's/^Theme=//p' /etc/plymouth/plymouthd.conf 2>/dev/null || true; }

# ------------------------------------------------------------------ preview
if [[ $mode == preview ]]; then
  if ((dry)); then
    note "would preview Plymouth in $preview_mode mode from a text console"
    exit 0
  fi
  if [[ -n ${WAYLAND_DISPLAY:-}${DISPLAY:-}${SWAYSOCK:-} && $force -eq 0 ]]; then
    die "run the preview from a text console (Ctrl+Alt+F3, log in, then sudo $0 --preview):
  plymouthd takes over the display and can conflict with a running compositor. (--force overrides)"
  fi
  command -v plymouthd >/dev/null || die "plymouth is not installed - install the splash first"
  console="$(tty)" || die "switch to a text console first (Ctrl+Alt+F3)"
  [[ $console =~ ^/dev/tty[0-9]+$ ]] || die "preview requires a text console (Ctrl+Alt+F3)"
  if plymouth --ping 2>/dev/null; then
    die "Plymouth is already active. Wait for it to finish before previewing."
  fi
  # plymouth only draws a graphical theme when the kernel cmdline has
  # "splash"; the running kernel may not (e.g. before the first reboot), so
  # hand it a cmdline that does. Without this the preview is a black screen.
  kcl="$(cat /proc/cmdline)"
  [[ " $kcl " == *" splash "* ]] || kcl="$kcl quiet splash"
  preview_log="$(mktemp /run/dmon-plymouth-preview.XXXXXXXX)"
  plymouthd --no-daemon --debug --mode="$preview_mode" --tty="$console" \
            --kernel-command-line="$kcl" >"$preview_log" 2>&1 &
  preview_pid=$!
  stop_preview() {
    if kill -0 "$preview_pid" 2>/dev/null; then
      timeout 2 plymouth quit 2>/dev/null || kill "$preview_pid" 2>/dev/null || true
    fi
    wait "$preview_pid" 2>/dev/null || true
  }
  trap stop_preview EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  for _ in {1..10}; do
    kill -0 "$preview_pid" 2>/dev/null || die "preview daemon exited (log: $preview_log)"
    plymouth --ping 2>/dev/null && break
    sleep 0.3
  done
  plymouth --ping 2>/dev/null || die "preview daemon did not become ready (log: $preview_log)"
  plymouth show-splash
  sleep 12
  stop_preview
  trap - EXIT
  say "$preview_mode preview finished (debug log: $preview_log)"
  exit 0
fi

# ------------------------------------------------------------------ uninstall
if [[ $mode == uninstall ]]; then
  [[ -f $STATE ]] || die "no install record at $STATE - nothing to undo"
  # shellcheck disable=SC1090
  source "$STATE"
  echo "Dmon Awakening - uninstall plan:"
  note "plymouth theme -> ${prev_theme:-(none: remove plymouthd.conf Theme)}"
  [[ ${added_hook:-0} == 1 ]] && note "remove 'plymouth' from mkinitcpio HOOKS"
  [[ -n ${added_args:-} ]] && note "remove kernel args: $added_args"
  [[ -n ${added_kargs:-} ]] && note "remove UKI args ($KCMD): $added_kargs"
  [[ -n ${removed_splash:-} ]] && note "restore the UKI stub logo (${removed_splash#*=})"
  [[ ${added_dropin:-0} == 1 ]] && note "remove $QUIT_DROPIN"
  [[ ${fast:-0} == 1 || -n ${old_modules:-} ]] && note "restore mkinitcpio MODULES/HOOKS, remove the GRUB rescue entry"
  note "remove $THEME_DIR, rebuild initramfs${loader:+ and $loader config}"
  note "the plymouth package stays installed (remove it with your package manager if wanted)"
  if ((!yes && !dry)); then read -rp "Proceed? [y/N] " r; [[ $r == [yY]* ]] || exit 1; fi
  backup /etc/mkinitcpio.conf /etc/default/grub /etc/plymouth/plymouthd.conf "$KCMD" /etc/mkinitcpio.d/*.preset
  if [[ -n ${added_kargs:-} && -f $KCMD ]]; then
    line=" $(uki_cmdline) "
    for w in $added_kargs; do line=${line// $w / }; done
    ((dry)) && note "would write $KCMD: $(echo $line | xargs)" || echo "$line" | xargs > "$KCMD"
  fi
  if [[ -n ${old_modules:-} ]]; then
    do_ sed -i -E "s|^MODULES=.*|$(echo "$old_modules" | base64 -d)|" "$MKCONF"
    [[ -n ${old_hooks:-} ]] && do_ sed -i -E "s|^HOOKS=.*|$(echo "$old_hooks" | base64 -d)|" "$MKCONF"
    for pf in /etc/mkinitcpio.d/*.preset; do
      do_ sed -i -E "s|--splash $STUB_BMP ?||; s| +\"$|\"|" "$pf"
    done
  fi
  if [[ -n ${removed_splash:-} ]]; then
    for pf in /etc/mkinitcpio.d/*.preset; do
      do_ sed -i -E "s|^(${removed_splash%%=*})=\"(.*)\"$|\1=\"--splash ${removed_splash#*=} \2\"|; s|=\"--splash (.*) \"$|=\"--splash \1\"|" "$pf"
    done
  fi
  [[ ${added_dropin:-0} == 1 ]] && do_ rm -f "$QUIT_DROPIN"
  if [[ -n ${prev_theme:-} && -d /usr/share/plymouth/themes/$prev_theme ]]; then
    do_ plymouth-set-default-theme "$prev_theme"
  elif [[ -f /etc/plymouth/plymouthd.conf ]]; then
    do_ sed -i '/^Theme=dmon$/d' /etc/plymouth/plymouthd.conf
  fi
  if [[ ${added_hook:-0} == 1 && -f /etc/mkinitcpio.conf ]]; then
    do_ sed -i -E '/^HOOKS=/ s/ plymouth\b//' /etc/mkinitcpio.conf
  fi
  if [[ -n ${added_args:-} ]]; then
    for w in $added_args; do
      if [[ $loader == grub ]]; then
        do_ sed -i -E "/^GRUB_CMDLINE_LINUX_DEFAULT=/ s/(\"| )${w//./\\.}( |\")/\1\2/; /^GRUB_CMDLINE_LINUX_DEFAULT=/ s/  +/ /g; /^GRUB_CMDLINE_LINUX_DEFAULT=/ s/\" /\"/; /^GRUB_CMDLINE_LINUX_DEFAULT=/ s/ \"$/\"/" /etc/default/grub
      elif [[ $loader == systemd-boot ]]; then
        for e in /boot/loader/entries/*.conf /efi/loader/entries/*.conf; do
          [[ -f $e ]] && do_ sed -i -E "/^options / s/ ${w//./\\.}\b//" "$e"
        done
      fi
    done
  fi
  do_ rm -rf "$THEME_DIR"
  rebuild_initramfs
  if [[ -n ${rescue_uki:-} ]]; then do_ rm -f "$RESCUE_GRUB" "$rescue_uki"; fi
  rebuild_loader
  do_ mv "$STATE" "$STATE.undone-$STAMP"
  say "Dmon Awakening removed. Backups: $STATE_DIR/$STAMP/"
  exit 0
fi

# ------------------------------------------------------------------ install
[[ -f $SRC/dmon.script ]] || die "theme not built: run rust/dmon-build/run.sh plymouth first"
prev="$(current_theme)"
[[ $prev == dmon && -f $STATE ]] && prev="$(sed -n 's/^prev_theme=//p' "$STATE")"
echo "Dmon Awakening - install plan (distro tools: $pm, $initramfs, $loader):"
command -v plymouthd >/dev/null || note "install the plymouth package ($pm)"
note "theme -> $THEME_DIR $( ((static)) && echo '(reduced motion)')"
note "default plymouth theme: ${prev:-none} -> dmon"
[[ $initramfs == mkinitcpio ]] && ! grep -qE '^HOOKS=.*\bplymouth\b' /etc/mkinitcpio.conf && note "add 'plymouth' to mkinitcpio HOOKS (after kms)"
note "kernel cmdline ($loader): ensure ${WANT_ARGS[*]}"
((uki)) && note "UKI cmdline ($KCMD): ensure ${WANT_ARGS[*]}"
((uki)) && grep -qsE '^[[:space:]]*[a-z]+_options=.*--splash' /etc/mkinitcpio.d/*.preset && note "UKI: remove the stub boot logo (--splash) so only Dmon is shown"
note "plymouth-quit: keep the last splash frame until the login screen draws"
grep -qs '^old_modules=.' "$STATE" && fast=1      # a re-run keeps fast mode
if ((fast)); then
  ((uki)) && [[ $initramfs == mkinitcpio ]] || die "--fast needs a mkinitcpio Unified Kernel Image"
  intel_gpu || die "--fast needs an Intel display GPU (i915)"
  [[ -f $(uki_path) || $dry -eq 1 ]] || die "boot image not found: $(uki_path)"
  note "FAST: mkinitcpio MODULES -> (i915), drop the 'kms' hook (NVIDIA loads after the disk is mounted)"
  note "FAST: boot image holds the full Dmon logo before and after the animation"
  note "FAST: current boot image kept as GRUB entry 'Arch Linux (before Dmon fast boot)'"
  WANT_ARGS+=(plymouth.use-simpledrm)
fi
note "rebuild initramfs ($initramfs) and boot config; backups -> $STATE_DIR/$STAMP/"
if ((!yes && !dry)); then read -rp "Proceed? [y/N] " r; [[ $r == [yY]* ]] || exit 1; fi

if ! command -v plymouthd >/dev/null; then
  case $pm in
    pacman) do_ pacman -S --needed --noconfirm plymouth ;;
    dnf) do_ dnf install -y plymouth plymouth-plugin-script ;;
    apt) do_ apt-get install -y plymouth ;;
    *) die "install plymouth with your package manager, then rerun" ;;
  esac
fi

do_ install -d "$STATE_DIR"
backup /etc/mkinitcpio.conf /etc/default/grub /etc/plymouth/plymouthd.conf "$KCMD"
compgen -G "/etc/mkinitcpio.d/*.preset" >/dev/null && backup /etc/mkinitcpio.d/*.preset

# a re-run keeps what an earlier run added, so --uninstall still undoes it
old_hook=0 old_args="" old_kargs="" old_splash="" old_dropin=0
if [[ -f $STATE ]]; then
  old_hook=$(sed -n 's/^added_hook=//p' "$STATE"); old_hook=${old_hook:-0}
  old_args=$(sed -n 's/^added_args="\(.*\)"/\1/p' "$STATE")
  old_kargs=$(sed -n 's/^added_kargs="\(.*\)"/\1/p' "$STATE")
  old_splash=$(sed -n 's/^removed_splash=//p' "$STATE")
  old_dropin=$(sed -n 's/^added_dropin=//p' "$STATE"); old_dropin=${old_dropin:-0}
fi

old_modules="" old_hooks="" old_rescue=""
if [[ -f $STATE ]]; then
  old_modules=$(sed -n 's/^old_modules=//p' "$STATE")
  old_hooks=$(sed -n 's/^old_hooks=//p' "$STATE")
  old_rescue=$(sed -n 's/^rescue_uki=//p' "$STATE")
fi
rescue_uki=$old_rescue
if ((fast)); then
  # keep the working image FIRST; never overwrite an existing rescue copy
  src=$(uki_path); esp=$(findmnt -no TARGET -T "$(dirname "$src")" 2>/dev/null || echo /boot)
  rescue_uki="$esp/EFI/dmon-rescue/arch-linux-previous.efi"
  if [[ ! -f $rescue_uki ]]; then
    if ((!dry)); then
      need=$(stat -c %s "$src"); free=$(df -B1 --output=avail "$esp" | tail -1)
      ((free > need + 100000000)) || die "not enough space on $esp for a rescue copy - nothing changed"
    fi
    do_ install -Dm644 "$src" "$rescue_uki"
  fi
  uuid=$(findmnt -no UUID -T "$esp" 2>/dev/null || true)
  if ((dry)); then note "would write $RESCUE_GRUB (chainload ${rescue_uki#"$esp"})"
  else
    [[ -n $uuid ]] || die "cannot read the UUID of $esp - nothing changed"
    cat > "$RESCUE_GRUB" <<GRUB
#!/bin/sh
exec tail -n +3 \$0
menuentry 'Arch Linux (before Dmon fast boot)' {
  insmod part_gpt
  insmod fat
  insmod chain
  search --no-floppy --fs-uuid --set=root $uuid
  chainloader ${rescue_uki#"$esp"}
}
GRUB
    chmod 755 "$RESCUE_GRUB"
    rebuild_loader      # rescue entry exists before the boot image changes
  fi
  say "rescue entry ready"
fi

do_ rm -rf "$THEME_DIR"
do_ install -d "$THEME_DIR"
do_ install -m644 "$SRC"/*.png "$SRC/dmon-stub.bmp" "$SRC/dmon.plymouth" "$SRC/dmon.script" "$THEME_DIR/"
if ((fast)) || [[ -n $old_modules ]]; then do_ sed -i 's/^stub = 0;/stub = 1;/' "$THEME_DIR/dmon.script"; fi
if ((static)); then do_ sed -i 's/^reduced = 0;/reduced = 1;/' "$THEME_DIR/dmon.script"; fi
say "theme installed"

added_hook=0
if [[ $initramfs == mkinitcpio ]] && ! grep -qE '^HOOKS=.*\bplymouth\b' /etc/mkinitcpio.conf; then
  if grep -qE '^HOOKS=.*\bkms\b' /etc/mkinitcpio.conf; then
    do_ sed -i -E '/^HOOKS=/ s/\bkms\b/kms plymouth/' /etc/mkinitcpio.conf
  elif grep -qE '^HOOKS=.*\bsystemd\b' /etc/mkinitcpio.conf; then
    do_ sed -i -E '/^HOOKS=/ s/\bsystemd\b/systemd plymouth/' /etc/mkinitcpio.conf
  else
    do_ sed -i -E '/^HOOKS=/ s/\budev\b/udev plymouth/' /etc/mkinitcpio.conf
  fi
  added_hook=1
  say "mkinitcpio: $(grep '^HOOKS=' /etc/mkinitcpio.conf)"
fi

added=()
case $loader in
  grub)
    line=$(sed -nE 's/^GRUB_CMDLINE_LINUX_DEFAULT="(.*)"/\1/p' /etc/default/grub)
    for w in "${WANT_ARGS[@]}"; do
      key=${w%%=*}
      [[ " $line " == *" $key="* || " $line " == *" $w "* ]] && continue
      line="$line $w"; added+=("$w")
    done
    line=$(echo "$line" | xargs)
    do_ sed -i -E "s|^GRUB_CMDLINE_LINUX_DEFAULT=.*|GRUB_CMDLINE_LINUX_DEFAULT=\"$line\"|" /etc/default/grub
    say "grub cmdline: $line" ;;
  systemd-boot)
    for e in /boot/loader/entries/*.conf /efi/loader/entries/*.conf; do
      [[ -f $e ]] || continue
      backup "$e"
      for w in "${WANT_ARGS[@]}"; do
        key=${w%%=*}
        grep -qE "^options .*(\s|^)${key}(=|\s|$)" "$e" && continue
        do_ sed -i -E "/^options / s/$/ $w/" "$e"
        [[ " ${added[*]} " == *" $w "* ]] || added+=("$w")
      done
    done
    say "systemd-boot entries updated" ;;
  *) note "unknown boot loader: add '${WANT_ARGS[*]}' to your kernel cmdline yourself" ;;
esac

# ---- Unified Kernel Image: cmdline + stub logo
kadded=()
removed_splash=$old_splash
if ((uki)); then
  line=$(uki_cmdline)
  for w in "${WANT_ARGS[@]}"; do
    key=${w%%=*}
    [[ " $line " == *" $key="* || " $line " == *" $w "* ]] && continue
    line="$line $w"; kadded+=("$w")
  done
  line=$(echo "$line" | xargs)
  if ((dry)); then note "would write $KCMD: $line"; else echo "$line" > "$KCMD"; fi
  say "UKI cmdline: $line"
  for pf in /etc/mkinitcpio.d/*.preset; do
    while read -r var bmp; do
      [[ -n $var ]] || continue
      do_ sed -i -E "/^${var}=/ s|--splash[= ]+[^ \"]+ ?||; /^${var}=/ s|=\" +|=\"|; /^${var}=/ s| +\"$|\"|" "$pf"
      [[ -z $removed_splash ]] && removed_splash="$var=$bmp"
      say "UKI stub logo removed ($var in $(basename "$pf"))"
    done < <(sed -nE 's/^[[:space:]]*([a-z]+_options)=.*--splash[= ]+([^ "]+).*/\1 \2/p' "$pf")
  done
fi

# ---- hand-off to the display manager without a console flash
added_dropin=$old_dropin
if [[ ! -f $QUIT_DROPIN ]]; then
  if ((dry)); then note "would write $QUIT_DROPIN"
  else
    install -d "$(dirname "$QUIT_DROPIN")"
    printf '%s\n' "# Dmon Awakening: keep the last splash frame until the display manager" \
      "# draws (no text console between boot and login). Remove to revert." \
      "[Service]" "ExecStart=" "ExecStart=-/usr/bin/plymouth quit --retain-splash" > "$QUIT_DROPIN"
    systemctl daemon-reload 2>/dev/null || true
  fi
  added_dropin=1
  say "plymouth-quit keeps the splash until login"
fi

if ((fast)); then
  [[ -n $old_modules ]] || old_modules=$(grep -m1 '^MODULES=' "$MKCONF" | base64 -w0)
  [[ -n $old_hooks ]] || old_hooks=$(grep -m1 '^HOOKS=' "$MKCONF" | base64 -w0)
  do_ sed -i -E 's/^MODULES=.*/MODULES=(i915)/; /^HOOKS=/ s/ kms\b//' "$MKCONF"
  for pf in /etc/mkinitcpio.d/*.preset; do
    grep -q "$STUB_BMP" "$pf" || do_ sed -i -E "/^default_options=/ s|=\"|=\"--splash $STUB_BMP |; /^default_options=/ s| +\"$|\"|" "$pf"
  done
  say "slim early boot: i915 only, full Dmon lockup in the boot image"
fi

do_ plymouth-set-default-theme dmon
if ((!dry)); then
  install -d /etc/plymouth
  touch /etc/plymouth/plymouthd.conf
  grep -q '^\[Daemon\]' /etc/plymouth/plymouthd.conf || printf '[Daemon]\n' >> /etc/plymouth/plymouthd.conf
  grep -q '^ShowDelay=' /etc/plymouth/plymouthd.conf || sed -i '/^\[Daemon\]/a ShowDelay=0' /etc/plymouth/plymouthd.conf
fi
rebuild_initramfs
if ((fast && !dry)); then
  built=$(uki_path); list=$(lsinitcpio -l "$built" 2>/dev/null || true)
  for need in i915.ko uas.ko plymouthd themes/dmon/dmon.script; do
    if [[ $list != *"$need"* ]]; then
      cp "$rescue_uki" "$built"
      sed -i -E "s|^MODULES=.*|$(echo "$old_modules" | base64 -d)|; s|^HOOKS=.*|$(echo "$old_hooks" | base64 -d)|" "$MKCONF"
      die "new boot image lacks $need - restored the previous image. Nothing to reboot-test."
    fi
  done
  say "new boot image verified: $(du -h "$built" | cut -f1) (was $(du -h "$rescue_uki" | cut -f1))"
fi
rebuild_loader

if ((!dry)); then
  {
    echo "# Dmon Awakening install record ($STAMP) - used by --uninstall"
    echo "prev_theme=${prev:-}"
    ((old_hook == 1)) && added_hook=1
    echo "added_hook=$added_hook"
    echo "added_args=\"$(echo $old_args ${added[*]} | xargs -n1 2>/dev/null | awk '!s[$0]++' | xargs)\""
    echo "added_kargs=\"$(echo $old_kargs ${kadded[*]} | xargs -n1 2>/dev/null | awk '!s[$0]++' | xargs)\""
    echo "removed_splash=$removed_splash"
    echo "added_dropin=$added_dropin"
    echo "old_modules=$old_modules"
    echo "old_hooks=$old_hooks"
    echo "rescue_uki=$rescue_uki"
    echo "loader=$loader"
    echo "initramfs=$initramfs"
  } > "$STATE"
fi
echo
say "Dmon Awakening installed. Reboot to see it; press Esc during boot for the verbose log."
note "undo: sudo $0 --uninstall"
