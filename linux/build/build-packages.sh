#!/usr/bin/env bash
# Build Dmon packages.
#   build-packages.sh [dmon] [swayfx] [archon]     (default: all)
# Uses makechrootpkg (devtools, clean chroot) when DMON_CHROOT points at a chroot
# made with mkarchroot; otherwise builds on the host with makepkg and says so:
# host builds are fine for development and local testing, not for releases.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
targets=("${@:-dmon swayfx archon}"); read -ra targets <<<"${targets[*]}"
pkgout="$DMON_OUT/packages"; mkdir -p "$pkgout"

build_dir() { # build_dir <dir>
  local dir=$1
  if [[ -n ${DMON_CHROOT:-} ]]; then
    command -v makechrootpkg >/dev/null || die "DMON_CHROOT is set but devtools (makechrootpkg) is missing"
    [[ -d $DMON_CHROOT/root ]] || die "initialize $DMON_CHROOT/root with mkarchroot first"
    (cd "$dir" && PKGDEST="$pkgout" SRCDEST="$DMON_OUT/srcdest" makechrootpkg -c -u -r "$DMON_CHROOT")
  else
    note "host build (no clean chroot): not suitable for release artifacts"
    (cd "$dir" && PKGDEST="$pkgout" SRCDEST="$DMON_OUT/srcdest" makepkg -f --cleanbuild --noconfirm)
  fi
}

for t in "${targets[@]}"; do
  case $t in
    dmon)
      "$DMON_ROOT/linux/build/dist.sh"
      [[ -s $DMON_OUT/keys/keyring/dmon.gpg ]] || "$DMON_ROOT/linux/build/keys.sh" export
      b="$DMON_OUT/build/dmon"; rm -rf "$b"; mkdir -p "$b"
      cp "$DMON_ROOT"/linux/packages/dmon/{PKGBUILD,*.install} "$b/"
      cp "$DMON_OUT/src/dmon-$DMON_VERSION.tar.gz" "$b/"
      cp "$DMON_OUT"/keys/keyring/{dmon.gpg,dmon-trusted,dmon-revoked} "$b/"
      printf '%s' "$DMON_REPO_URL" > "$b/repo-url"
      sums=""
      for f in "dmon-$DMON_VERSION.tar.gz" dmon.gpg dmon-trusted dmon-revoked repo-url; do
        sums+="'$(sha256sum "$b/$f" | cut -d' ' -f1)' "
      done
      sed -i "s|@PKGVER@|$DMON_VERSION|; s|@SHA256SUMS@|${sums% }|" "$b/PKGBUILD"
      say "building Dmon packages $DMON_VERSION"
      build_dir "$b" ;;
    swayfx)
      b="$DMON_OUT/build/swayfx"; rm -rf "$b"; mkdir -p "$b"
      cp -a "$DMON_ROOT"/linux/packages/swayfx/. "$b/"
      say "building SwayFX (third party, pinned source)"
      build_dir "$b" ;;
    archon)
      b="$DMON_OUT/build/archon"; rm -rf "$b"; mkdir -p "$b"
      cp "$DMON_ROOT"/linux/packages/archon/PKGBUILD "$b/"
      say "building Archon (pinned source)"
      build_dir "$b" ;;
    *) die "unknown target $t (dmon, swayfx, archon)" ;;
  esac
done
ls -1 "$pkgout"/*.pkg.tar.zst 2>/dev/null | sed 's/^/  /'
