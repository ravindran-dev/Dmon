#!/usr/bin/env bash
# Build a Dmon Linux ISO with mkarchiso.
#   linux/build/build-iso.sh net    smaller ISO; Arch packages download during install
#   linux/build/build-iso.sh full   includes Standard and Minimal offline packages
# Needs: archiso, a built repository, and root or working user namespaces
# (make packages repository, as your normal user, first).
# Environment: DMON_TEST_HOOKS=1 adds the unattended VM-test hook (never for releases).
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
variant="${1:-net}"
[[ $variant == net || $variant == full ]] || die "usage: build-iso.sh net|full"
command -v mkarchiso >/dev/null || die "archiso is not installed (sudo pacman -S archiso)"
key_command=()
if ((EUID != 0)); then
  key_command=(unshare --map-auto --map-root-user --)
  "${key_command[@]}" true || die "mkarchiso needs root or working user namespaces"
fi
releng=/usr/share/archiso/configs/releng
[[ -d $releng ]] || die "$releng missing"
repo="$DMON_OUT/repo/$DMON_CHANNEL/$ARCH"
[[ -f $repo/dmon.db.tar.zst ]] || die "no repository at $repo (run: make packages repository)"

kind="$variant"
if [[ ${DMON_TEST_HOOKS:-0} == 1 ]]; then kind="$variant-test"; fi
work="$DMON_OUT/iso/work-$kind"; prof="$DMON_OUT/iso/profile-$kind"; isodir="$DMON_OUT/iso"
# a rootless build leaves files owned by mapped users: remove them in the same namespace
"${key_command[@]}" rm -rf "$work" "$prof"; mkdir -p "$isodir"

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
      "$prof"/airootfs/etc/systemd/system/dbus-org.freedesktop.{network1,resolve1}.service \
      "$prof"/airootfs/etc/systemd/system/sysinit.target.wants/systemd-time-wait-sync.service \
      "$prof"/airootfs/etc/resolv.conf
sed -i '/choose-mirror\|Installation_guide\|livecd-sound\|automated_script/d' "$prof/profiledef.sh"
cp -a "$DMON_ROOT/linux/iso/profile/." "$prof/"

say "embedding the Dmon repository"
install -d "$prof/airootfs/opt/dmon/repo/dmon"
cp -a "$repo"/. "$prof/airootfs/opt/dmon/repo/dmon/"
gpgdir="$work/gnupg"; install -d -m700 "$gpgdir"
"${key_command[@]}" pacman-key --gpgdir "$gpgdir" --init >/dev/null
"${key_command[@]}" pacman-key --gpgdir "$gpgdir" --populate archlinux >/dev/null
"${key_command[@]}" pacman-key --gpgdir "$gpgdir" --add "$DMON_OUT/keys/keyring/dmon.gpg" >/dev/null
"${key_command[@]}" pacman-key --gpgdir "$gpgdir" --lsign-key "$(cut -d: -f1 "$DMON_OUT/keys/keyring/dmon-trusted")" >/dev/null
install -d "$DMON_OUT/iso-cache"
sed -i "s|@DMON_REPO@|$repo|; s|@GPGDIR@|$gpgdir|; s|@CACHE@|$DMON_OUT/iso-cache|" "$prof/pacman.conf"

if [[ -n $DMON_REPO_URL ]]; then
  note "public repository: $DMON_REPO_URL"
fi
if [[ ${DMON_TEST_HOOKS:-0} == 1 ]]; then
  note "TEST BUILD: unattended VM-test hook enabled"
  echo "test build" > "$prof/airootfs/etc/dmon/test-hooks"
  ln -sf ../dmon-test-hook.service "$prof/airootfs/etc/systemd/system/multi-user.target.wants/dmon-test-hook.service"
else
  rm -f "$prof/airootfs/usr/local/bin/dmon-test-hook" \
        "$prof/airootfs/etc/systemd/system/dmon-test-hook.service"
  sed -i '\|/usr/local/bin/dmon-test-hook|d' "$prof/profiledef.sh"
fi

if [[ $variant == full ]]; then
  offline="$prof/airootfs/opt/dmon/repo/offline"
  if [[ -n ${DMON_OFFLINE_REPO:-} ]]; then
    db="$DMON_OFFLINE_REPO/dmon-offline.db.tar.zst"
    gpgv --keyring "$DMON_OUT/keys/keyring/dmon.gpg" "$db.sig" "$db" ||
      die "the supplied offline repository database failed signature verification"
    for pkg in "$DMON_OFFLINE_REPO"/dmon-*.pkg.tar.zst "$DMON_OFFLINE_REPO"/swayfx-*.pkg.tar.zst "$DMON_OFFLINE_REPO"/archon-*.pkg.tar.zst; do
      cmp -s "$pkg" "$repo/${pkg##*/}" ||
        die "offline package differs from staging: ${pkg##*/}"
    done
    say "reusing the signed offline repository"
    cp -al "$DMON_OFFLINE_REPO" "$offline" || {
      rm -rf "$offline"
      cp -a "$DMON_OFFLINE_REPO" "$offline"
    }
  else
    say "resolving the offline dependency closure"
    "$DMON_ROOT/linux/build/offline-repo.sh" "$offline" "$gpgdir"
  fi
fi

say "running mkarchiso"
mkdir -p "$work/output"
mkarchiso -v -w "$work" -o "$work/output" "$prof"
shopt -s nullglob
images=("$work"/output/dmon-linux-*-x86_64.iso)
((${#images[@]} == 1)) || die "expected exactly one Dmon ISO from mkarchiso"
built="${images[0]}"
final="$isodir/${built##*/}"
final="${final%.iso}-$kind.iso"
mv -f "$built" "$final"
checksum=$(mktemp "$final.sha256.XXXXXXXX")
(cd "$isodir" && sha256sum "$(basename "$final")") > "$checksum"
chmod 644 "$checksum"
mv -f "$checksum" "$final.sha256"
outputs=("$final" "$final.sha256")
if [[ $kind == "$variant" && -n $DMON_SIGN_KEY ]]; then
  gpg --homedir "$DMON_GNUPGHOME" --batch --yes --local-user "$DMON_SIGN_KEY" \
      --detach-sign --output "$final.sig" "$final"
  outputs+=("$final.sig")
fi
[[ -n ${SUDO_UID:-} ]] && chown "$SUDO_UID:$SUDO_GID" "${outputs[@]}"
say "ISO: $final ($(du -h "$final" | cut -f1))"
