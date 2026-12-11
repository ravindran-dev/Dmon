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
  (cd "$dir" && repo-add --sign --key "$key" --verify --new dmon.db.tar.zst "${latest[@]}" >/dev/null)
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
    [[ -f $src/dmon.db.tar.zst ]] || die "no staging repository"
    [[ -f $DMON_OUT/test-results/vm-passed ]] || die "staging has not passed 'make test-vm'; refusing to promote"
    mkdir -p "$dst"; cp -f "$src"/*.pkg.tar.zst "$src"/*.sig "$dst/"
    DMON_CHANNEL=stable; build_repo stable ;;
  *) die "usage: repo.sh build|promote" ;;
esac
