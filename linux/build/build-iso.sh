#!/usr/bin/env bash
# Build a Dmon Linux ISO with mkarchiso.
#   sudo linux/build/build-iso.sh net    smaller ISO; Arch packages download during install
#   sudo linux/build/build-iso.sh full   complete offline package repository on the medium
# Needs: root (mkarchiso mounts and chroots), archiso, a built repository
# (make packages repository, as your normal user, first).
# Environment: DMON_TEST_HOOKS=1 adds the unattended VM-test hook (never for releases).
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
variant="${1:-net}"
[[ $variant == net || $variant == full ]] || die "usage: build-iso.sh net|full"
((EUID == 0)) || die "mkarchiso needs root: sudo $0 $variant"
command -v mkarchiso >/dev/null || die "archiso is not installed (sudo pacman -S archiso)"
releng=/usr/share/archiso/configs/releng
[[ -d $releng ]] || die "$releng missing"
repo="$DMON_OUT/repo/$DMON_CHANNEL/$ARCH"
[[ -f $repo/dmon.db.tar.zst ]] || die "no repository at $repo (run: make packages repository)"

work="$DMON_OUT/iso/work-$variant"; prof="$DMON_OUT/iso/profile-$variant"; isodir="$DMON_OUT/iso"
rm -rf "$work" "$prof"; mkdir -p "$isodir"

say "assembling profile from releng + linux/iso/profile ($variant)"
cp -a "$releng" "$prof"
# releng pieces Dmon replaces or does not ship
rm -rf "$prof/efiboot" "$prof/packages.aarch64" "$prof/bootstrap_packages" \
       "$prof/airootfs/etc/systemd/network" "$prof/airootfs/etc/systemd/networkd.conf.d" \
       "$prof/airootfs/etc/systemd/resolved.conf.d" "$prof/airootfs/etc/systemd/system/cloud-init.target.wants" \
       "$prof/airootfs/root/.automated_script.sh" "$prof/airootfs/root/.zlogin" \
       "$prof/airootfs/usr/local/bin/choose-mirror" "$prof/airootfs/usr/local/bin/Installation_guide" \
       "$prof/airootfs/usr/local/bin/livecd-sound" "$prof/airootfs/usr/local/share/livecd-sound"
for unit in sshd iwd systemd-networkd systemd-resolved choose-mirror livecd-talk vboxservice vmtoolsd \
            vmware-vmblock-fuse hv_fcopy_daemon hv_kvp_daemon hv_vss_daemon ModemManager; do
  rm -f "$prof/airootfs/etc/systemd/system/multi-user.target.wants/$unit.service"
done
rm -f "$prof"/airootfs/etc/systemd/system/{choose-mirror,livecd-talk,livecd-alsa-unmuter}.service \
      "$prof"/airootfs/etc/systemd/system/sound.target.wants/livecd-alsa-unmuter.service \
      "$prof"/airootfs/etc/systemd/system/sockets.target.wants/systemd-networkd.socket \
      "$prof"/airootfs/etc/systemd/system/network-online.target.wants/systemd-networkd-wait-online.service \
      "$prof"/airootfs/etc/systemd/system/dbus-org.freedesktop.{network1,resolve1}.service
sed -i '/choose-mirror\|Installation_guide\|livecd-sound\|automated_script/d' "$prof/profiledef.sh"
cp -a "$DMON_ROOT/linux/iso/profile/." "$prof/"

say "embedding the Dmon repository"
install -d "$prof/airootfs/opt/dmon/repo/dmon"
cp -a "$repo"/. "$prof/airootfs/opt/dmon/repo/dmon/"
gpgdir="$work/gnupg"; install -d -m700 "$gpgdir"
pacman-key --gpgdir "$gpgdir" --init >/dev/null
pacman-key --gpgdir "$gpgdir" --populate archlinux >/dev/null
pacman-key --gpgdir "$gpgdir" --add "$DMON_OUT/keys/keyring/dmon.gpg" >/dev/null
pacman-key --gpgdir "$gpgdir" --lsign-key "$(cut -d: -f1 "$DMON_OUT/keys/keyring/dmon-trusted")" >/dev/null
sed -i "s|@DMON_REPO@|$repo|; s|@GPGDIR@|$gpgdir|" "$prof/pacman.conf"

if [[ -n $DMON_REPO_URL ]]; then
  note "public repository: $DMON_REPO_URL"
fi
if [[ ${DMON_TEST_HOOKS:-0} == 1 ]]; then
  note "TEST BUILD: unattended VM-test hook enabled"
  echo "test build" > "$prof/airootfs/etc/dmon/test-hooks"
  ln -sf ../dmon-test-hook.service "$prof/airootfs/etc/systemd/system/multi-user.target.wants/dmon-test-hook.service"
  printf 'jq\n' >> "$prof/packages.x86_64"
fi

if [[ $variant == full ]]; then
  say "resolving the offline dependency closure"
  "$DMON_ROOT/linux/build/offline-repo.sh" "$prof/airootfs/opt/dmon/repo/offline" "$gpgdir"
fi

say "running mkarchiso"
mkarchiso -v -w "$work" -o "$isodir" "$prof"
built="$(ls -t "$isodir"/dmon-linux-*-x86_64.iso | head -1)"
final="$isodir/dmon-linux-$(date +%Y.%m.%d)-x86_64-$variant.iso"
mv -f "$built" "$final"
(cd "$isodir" && sha256sum "$(basename "$final")" > "$(basename "$final").sha256")
[[ -n ${SUDO_UID:-} ]] && chown "$SUDO_UID:$SUDO_GID" "$final" "$final.sha256"
say "ISO: $final ($(du -h "$final" | cut -f1))"
