# shellcheck shell=bash
# Shared settings for Dmon Build scripts. Override with environment variables.
set -euo pipefail
DMON_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DMON_VERSION="${DMON_VERSION:-$(<"$DMON_ROOT/linux/VERSION")}"
DMON_OUT="${DMON_OUT:-$DMON_ROOT/linux/out}"          # all artifacts (git-ignored)
DMON_CHANNEL="${DMON_CHANNEL:-staging}"               # staging | stable
DMON_REPO_URL="${DMON_REPO_URL:-}"                    # public Server URL, empty until one exists
DMON_GNUPGHOME="${DMON_GNUPGHOME:-$DMON_OUT/keys/gnupg}"
DMON_SIGN_KEY="${DMON_SIGN_KEY:-}"                    # fingerprint; dev key used when empty
# This constant is used by the build scripts that source this file.
# shellcheck disable=SC2034
ARCH=x86_64
c_ok=$'\e[38;2;184;245;61m'; c_dim=$'\e[2m'; c_err=$'\e[38;2;255;92;122m'; c_off=$'\e[0m'
say()  { printf '%s==>%s %s\n' "$c_ok" "$c_off" "$*"; }
note() { printf '%s  -> %s%s\n' "$c_dim" "$*" "$c_off"; }
die()  { printf '%s==> ERROR:%s %s\n' "$c_err" "$c_off" "$*" >&2; exit 1; }
sign_key() {
  if [[ -n $DMON_SIGN_KEY ]]; then printf '%s\n' "$DMON_SIGN_KEY"; return; fi
  [[ -s $DMON_OUT/keys/fingerprint ]] || die "no signing key: run 'make keys' (development) or set DMON_SIGN_KEY"
  cat "$DMON_OUT/keys/fingerprint"
}

iso_root_offset() {
  local lba
  lba=$(xorriso -indev "$1" -find /dmon/x86_64/airootfs.sfs -type f -exec report_lba -- 2>/dev/null |
    awk -F, '/^File data lba:/ {
      # a file over 4 GiB has several extents: usable only when they follow each other
      if (next_lba && $2 + 0 != next_lba) exit 1
      if (!next_lba) print $2 + 0
      next_lba = $2 + $3 }') || return
  [[ $lba =~ ^[0-9]+$ ]] || return 1
  printf '%s\n' "$((lba * 2048))"
}
