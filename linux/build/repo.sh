#!/usr/bin/env bash
# Signed pacman repository from linux/out/packages.
#   repo.sh [build]             sign packages and (re)build the database for $DMON_CHANNEL
#   repo.sh promote             copy the staging repository to stable (after testing)
# Layout: linux/out/repo/<channel>/x86_64/{dmon.db*, dmon.files*, *.pkg.tar.zst, *.sig, manifest.json}
# Keeps the previous version of each package for downgrades (pacman -U).
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
export GNUPGHOME="$DMON_GNUPGHOME"
key="$(sign_key)"

build_repo() {
  local channel=$1 dir="$DMON_OUT/repo/$1/$ARCH"
  mkdir -p "$dir"
  shopt -s nullglob
  local new=("$DMON_OUT"/packages/*.pkg.tar.zst)
  ((${#new[@]})) || die "no packages in $DMON_OUT/packages (run make packages)"
  for p in "${new[@]}"; do
    name="$(basename "$p")"
    [[ $name == *-debug-* ]] && continue
    # dmon-mirrorlist without a server is not useful to anyone: do not publish it
    if [[ $name == dmon-mirrorlist-* && -z $DMON_REPO_URL ]]; then note "skip $name (no DMON_REPO_URL)"; continue; fi
    cp -f "$p" "$dir/"
    gpg --batch --yes --detach-sign --no-armor --local-user "$key" -o "$dir/$name.sig" "$dir/$name"
  done
  # repo-add: add the newest file of each package, keep one older version on disk
  mapfile -t latest < <(cd "$dir" && for f in *.pkg.tar.zst; do
      printf '%s\t%s\n' "$(bsdtar -xOf "$f" .PKGINFO | awk -F' = ' '$1=="pkgname"{print $2}')" "$f"; done |
    sort -t$'\t' -k1,1 -k2,2V | awk -F'\t' '{last[$1]=$2} END{for(k in last) print last[k]}' | sort)
  (cd "$dir" && repo-add --sign --key "$key" --verify dmon.db.tar.zst "${latest[@]}" >/dev/null)
  (cd "$dir" && for f in *.pkg.tar.zst; do
      n="$(bsdtar -xOf "$f" .PKGINFO | awk -F' = ' '$1=="pkgname"{print $2}')"; printf '%s\t%s\n' "$n" "$f"
    done | sort -t$'\t' -k1,1 -k2,2Vr | awk -F'\t' '{c[$1]++; if (c[$1] > 2) print $2}' |
    while read -r old; do rm -f "$old" "$old.sig"; done)
  python3 -I "$DMON_ROOT/linux/build/manifest.py" "$dir" "$channel" "$key"
  say "repository $channel: $dir (${#latest[@]} packages, signed by $key)"
}

case "${1:-build}" in
  build) build_repo "$DMON_CHANNEL" ;;
  promote)
    src="$DMON_OUT/repo/staging/$ARCH"; dst="$DMON_OUT/repo/stable/$ARCH"
    iso="${2:-}"
    [[ -f $iso && ( $iso == *-full.iso || $iso == *-net.iso ) ]] || die "provide the tested Full or Net ISO (make release RELEASE_ISO=...)"
    [[ -n $DMON_SIGN_KEY && $DMON_REPO_URL == https://?* ]] ||
      die "promotion requires a release signing key and public HTTPS repository URL"
    if [[ -s $DMON_OUT/keys/fingerprint && $key == "$(<"$DMON_OUT/keys/fingerprint")" ]] ||
      gpg --batch --with-colons --list-keys "$key" |
        awk -F: '$1 == "uid" && $10 ~ /<dev@dmon\.invalid>$/ {dev = 1} END {exit !dev}'; then
      die "promotion cannot use the development signing key"
    fi
    [[ -f $iso.sig ]] || die "release ISO needs a detached signature"
    gpgv --keyring "$DMON_OUT/keys/keyring/dmon.gpg" "$iso.sig" "$iso" ||
      die "release ISO signature verification failed"
    [[ -f $src/manifest.json && -f $src/dmon.db.tar.zst ]] || die "no staging repository"
    [[ "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["signing_key"])' "$src/manifest.json")" == "$key" ]] ||
      die "staging was signed with a different key"
    stamp="$DMON_OUT/test-results/vm-passed"
    boots="$DMON_OUT/test-results/$(basename "$iso").boot-passed"
    [[ -f $stamp && -f $boots ]] || die "staging must pass VM installs and the release ISO must pass a boot test"
    sha256sum --status --check "$stamp" && sha256sum --status --check "$boots" ||
      die "the tested ISO or repository has changed"
    grep -Fq "  $src/manifest.json" "$stamp" &&
      grep -Fxq "$(sha256sum -- "$(realpath "$iso")")" "$boots" || die "test receipts do not match this release"
    read -r _ tested_iso < "$stamp"
    offset=$(iso_root_offset "$iso") || die "cannot read the release ISO filesystem"
    release_fs=(unsquashfs -processors 1 -offset "$offset" -cat "$iso")
    for item in manifest.json dmon.db.tar.zst; do
      "${release_fs[@]}" "opt/dmon/repo/dmon/$item" | cmp -s - "$src/$item" ||
        die "the ISO contains a different Dmon repository: $item"
    done
    if [[ $iso == *-full.iso ]]; then
      [[ $tested_iso == *-full-test.iso ]] || die "the Full ISO needs offline install tests"
      tested_offset=$(iso_root_offset "$tested_iso") || die "cannot read the tested ISO filesystem"
      offline_db=opt/dmon/repo/offline/dmon-offline.db.tar.zst
      tested_db=$(unsquashfs -processors 1 -offset "$tested_offset" -cat "$tested_iso" "$offline_db" | sha256sum) ||
        die "cannot read the tested offline package database"
      release_db=$("${release_fs[@]}" "$offline_db" | sha256sum) || die "cannot read the release offline package database"
      [[ $tested_db == "$release_db" ]] || die "the Full ISO contains a different offline package snapshot"
    fi
    mkdir -p "$dst"; cp -f "$src"/*.pkg.tar.zst "$src"/*.sig "$dst/"
    DMON_CHANNEL=stable; build_repo stable ;;
  *) die "usage: repo.sh build|promote" ;;
esac
