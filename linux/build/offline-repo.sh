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
tmp="$(mktemp -d "$DMON_OUT/offline.XXXXXXXX")"; trap 'rm -rf "$tmp"' EXIT
db="$tmp/db"; cache="$tmp/cache"; mkdir -p "$db" "$cache" "$out"
repo="$DMON_OUT/repo/$DMON_CHANNEL/$ARCH"
runner=()
if ((EUID != 0)); then runner=(unshare --map-auto --map-root-user --); fi
mirrors="$DMON_ROOT/linux/iso/profile/airootfs/etc/pacman.d/mirrorlist"
cat > "$tmp/pacman.conf" <<CONF
[options]
Architecture = x86_64
SigLevel = Required DatabaseOptional
GPGDir = $gpgdir
ParallelDownloads = 8
[dmon]
SigLevel = Required
Server = file://$repo
[core]
Include = $mirrors
[extra]
Include = $mirrors
CONF
# Everything the installer offers offline: base + standard and minimal profiles,
# every kernel, microcode, Mesa drivers and the optional-software list.
list="$("$DMON_ROOT/rust/dmon-build/run.sh" offline-packages)"
mapfile -t pkgs <<< "$list"
pacman=("${runner[@]}" pacman --config "$tmp/pacman.conf" --dbpath "$db")
cache_dirs=("$cache" "$DMON_OUT/iso-cache" /var/cache/pacman/pkg)
"${pacman[@]}" -Sy --noconfirm
cache_args=()
for dir in "${cache_dirs[@]}"; do cache_args+=(--cachedir "$dir"); done
"${pacman[@]}" "${cache_args[@]}" -Sw --noconfirm "${pkgs[@]}"
"${pacman[@]}" -Sp --print-format '%l' "${pkgs[@]}" > "$tmp/urls"
sort -u "$tmp/urls" | while IFS= read -r url; do
  name="${url##*/}"
  case $url in
    file://*) src="${url#file://}"; cp -- "$src" "$src.sig" "$out/" ;;
    https://*)
      for dir in "${cache_dirs[@]}"; do
        [[ ! -f $dir/$name ]] || { cp -l -- "$dir/$name" "$out/" 2>/dev/null || cp -- "$dir/$name" "$out/"; break; }
      done
      [[ -f $out/$name ]] || die "downloaded package missing: $name"
      for dir in "${cache_dirs[@]}"; do
        [[ ! -f $dir/$name.sig ]] || { cp -- "$dir/$name.sig" "$out/"; break; }
      done
      if [[ ! -f $out/$name.sig ]]; then
        curl --retry 2 -fsSL -o "$out/$name.sig" "$url.sig"
      fi ;;
    *) die "unexpected package source: $url" ;;
  esac
  gpg --homedir "$gpgdir" --verify "$out/$name.sig" "$out/$name" 2>/dev/null ||
    die "signature check failed: $name"
done
(cd "$out" && repo-add --sign --key "$key" dmon-offline.db.tar.zst ./*.pkg.tar.zst >/dev/null)
# The package lists of the same moment: the installer gives them to the new
# system, so that Archon and pacman know every Arch package before the first update.
install -Dpm644 -t "$out/arch-lists" "$db/sync/core.db" "$db/sync/extra.db"
say "offline repository: $(ls "$out"/*.pkg.tar.zst | wc -l) packages, $(du -sh "$out" | cut -f1)"
