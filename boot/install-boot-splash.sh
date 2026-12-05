#!/usr/bin/env bash
# Dmon Awakening - install / uninstall the Dmon Plymouth boot splash.
#
#   sudo boot/install-boot-splash.sh              install (asks first)
#   sudo boot/install-boot-splash.sh --static     install the reduced-motion variant
#   sudo boot/install-boot-splash.sh --uninstall  undo exactly what install changed
#   sudo boot/install-boot-splash.sh --dry-run    show the plan, change nothing
#   sudo boot/install-boot-splash.sh --preview    run the splash for 12 s (from a TEXT console)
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

mode=install static=0 dry=0 yes=0 force=0
for a in "$@"; do
  case $a in
    --uninstall) mode=uninstall ;;
    --preview)   mode=preview ;;
    --static)    static=1 ;;
    --dry-run|-n) dry=1 ;;
    --yes|-y)    yes=1 ;;
    --force)     force=1 ;;
    -h|--help)   sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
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
  if [[ -n ${WAYLAND_DISPLAY:-}${DISPLAY:-}${SWAYSOCK:-} && $force -eq 0 ]]; then
    die "run the preview from a text console (Ctrl+Alt+F3, log in, then sudo $0 --preview):
  plymouthd takes over the display and can conflict with a running compositor. (--force overrides)"
  fi
  command -v plymouthd >/dev/null || die "plymouth is not installed - install the splash first"
  # plymouth only draws a graphical theme when the kernel cmdline has
  # "splash"; the running kernel may not (e.g. before the first reboot), so
  # hand it a cmdline that does. Without this the preview is a black screen.
  kcl="$(cat /proc/cmdline)"
  [[ " $kcl " == *" splash "* ]] || kcl="$kcl quiet splash"
  plymouth --ping 2>/dev/null && plymouth quit 2>/dev/null || true
  plymouthd --no-daemon --debug --mode=boot --tty="$(tty 2>/dev/null || echo /dev/tty1)" \
            --kernel-command-line="$kcl" >/tmp/dmon-plymouth-preview.log 2>&1 &
  for _ in 1 2 3 4 5 6 7 8 9 10; do plymouth --ping 2>/dev/null && break; sleep 0.3; done
  plymouth show-splash
  sleep 12
  plymouth quit
  wait || true
  say "preview finished (debug log: /tmp/dmon-plymouth-preview.log)"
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
  note "remove $THEME_DIR, rebuild initramfs${loader:+ and $loader config}"
  note "the plymouth package stays installed (remove it with your package manager if wanted)"
  if ((!yes && !dry)); then read -rp "Proceed? [y/N] " r; [[ $r == [yY]* ]] || exit 1; fi
  backup /etc/mkinitcpio.conf /etc/default/grub /etc/plymouth/plymouthd.conf "$KCMD" /etc/mkinitcpio.d/*.preset
  if [[ -n ${added_kargs:-} && -f $KCMD ]]; then
    line=" $(uki_cmdline) "
    for w in $added_kargs; do line=${line// $w / }; done
    ((dry)) && note "would write $KCMD: $(echo $line | xargs)" || echo "$line" | xargs > "$KCMD"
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
  rebuild_loader
  do_ mv "$STATE" "$STATE.undone-$STAMP"
  say "Dmon Awakening removed. Backups: $STATE_DIR/$STAMP/"
  exit 0
fi

# ------------------------------------------------------------------ install
[[ -f $SRC/dmon.script ]] || die "theme not built: run boot/plymouth/build.py first"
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

do_ rm -rf "$THEME_DIR"
do_ install -d "$THEME_DIR"
do_ install -m644 "$SRC"/*.png "$SRC/dmon.plymouth" "$SRC/dmon.script" "$THEME_DIR/"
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

do_ plymouth-set-default-theme dmon
if ((!dry)); then
  install -d /etc/plymouth
  touch /etc/plymouth/plymouthd.conf
  grep -q '^\[Daemon\]' /etc/plymouth/plymouthd.conf || printf '[Daemon]\n' >> /etc/plymouth/plymouthd.conf
  grep -q '^ShowDelay=' /etc/plymouth/plymouthd.conf || sed -i '/^\[Daemon\]/a ShowDelay=0' /etc/plymouth/plymouthd.conf
fi
rebuild_initramfs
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
    echo "loader=$loader"
    echo "initramfs=$initramfs"
  } > "$STATE"
fi
echo
say "Dmon Awakening installed. Reboot to see it; press Esc during boot for the verbose log."
note "undo: sudo $0 --uninstall"
