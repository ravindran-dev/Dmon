#!/usr/bin/env bash
# Source tarball of the Dmon repository working tree (tracked + untracked, not ignored),
# so local, uncommitted work builds too. Output: linux/out/src/dmon-VERSION.tar.gz
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
out="$DMON_OUT/src/dmon-$DMON_VERSION.tar.gz"
mkdir -p "$DMON_OUT/src"
cd "$DMON_ROOT" || exit
# reproducible: fixed owner, sorted names, mtime = last commit
epoch="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
git ls-files -z --cached --others --exclude-standard \
  | grep -zv -e '^linux/out/' -e '__pycache__' -e '\.pyc$' \
  | while IFS= read -r -d '' path; do
      if [[ -e $path || -L $path ]]; then printf '%s\0' "$path"; fi
    done \
  | sort -zu \
  | tar --null --no-recursion -T - --transform "s,^,dmon-$DMON_VERSION/,S" \
        --owner=0 --group=0 --numeric-owner --mtime="@$epoch" --mode='go-w' -czf "$out"
say "source: $out ($(du -h "$out" | cut -f1))"
