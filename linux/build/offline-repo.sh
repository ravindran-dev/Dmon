#!/usr/bin/env bash
# Full ISO: build a signed repository holding the complete dependency closure
# of every package the installer can select offline, so installation works
# with networking disabled.
#   offline-repo.sh OUTDIR GPGDIR      (run by build-iso.sh as root)
# Arch packages keep their own detached signatures (downloaded from the mirror);
# the database is signed with the Dmon key.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
out=$1 gpgdir=$2
export GNUPGHOME="$DMON_GNUPGHOME"
key="$(sign_key)"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
db="$tmp/db"; cache="$tmp/cache"; mkdir -p "$db" "$cache" "$out"
repo="$DMON_OUT/repo/$DMON_CHANNEL/$ARCH"
cat > "$tmp/pacman.conf" <<CONF
[options]
Architecture = x86_64
SigLevel = Required DatabaseOptional
GPGDir = $gpgdir
[dmon]
Server = file://$repo
[core]
Include = /etc/pacman.d/mirrorlist
[extra]
Include = /etc/pacman.d/mirrorlist
CONF
# Everything the installer offers offline: base + standard and minimal profiles,
# every kernel, microcode, Mesa drivers and the optional-software list.
pkgs="$(python3 -I - "$DMON_ROOT/linux/installer" <<'PY'
import sys; sys.path.insert(0, sys.argv[1])
from dmon_installer import packages as p
s = set(p.BASE) | set(p.KERNELS) | {"intel-ucode", "amd-ucode", "efibootmgr", "os-prober", "ntfs-3g",
     "btrfs-progs", "cryptsetup", "zram-generator", "bluez", "bluez-utils", "vulkan-intel",
     "intel-media-driver", "vulkan-radeon"} | set(p.OPTIONAL)
s |= set(p.PROFILE_PACKAGES["standard"]) | set(p.PROFILE_PACKAGES["minimal"])
s |= {f"{k}-headers" for k in p.KERNELS}
print(" ".join(sorted(s)))
PY
)"
pacman --config "$tmp/pacman.conf" --dbpath "$db" -Sy >/dev/null
# shellcheck disable=SC2086
pacman --config "$tmp/pacman.conf" --dbpath "$db" --cachedir "$cache" -Sw --noconfirm $pkgs >/dev/null
# fetch the matching Arch signatures and verify every package
# shellcheck disable=SC2086
pacman --config "$tmp/pacman.conf" --dbpath "$db" -Sp --print-format '%l' $pkgs | sort -u | while read -r url; do
  f="$cache/$(basename "$url")"
  case $url in file://*) cp "${url#file://}.sig" "$f.sig" ;; *) curl -fsSL -o "$f.sig" "$url.sig" ;; esac
  gpg --homedir "$gpgdir" --verify "$f.sig" "$f" 2>/dev/null || die "signature check failed: $(basename "$f")"
done
mv "$cache"/*.pkg.tar.zst "$cache"/*.sig "$out/"
(cd "$out" && repo-add --sign --key "$key" dmon-offline.db.tar.zst ./*.pkg.tar.zst >/dev/null)
say "offline repository: $(ls "$out"/*.pkg.tar.zst | wc -l) packages, $(du -sh "$out" | cut -f1)"
