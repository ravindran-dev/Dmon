#!/usr/bin/env bash
# Dmon signing keys.
#   keys.sh dev      create a throwaway DEVELOPMENT key in linux/out/keys (never for releases)
#   keys.sh export   export the public keyring for dmon-keyring from $DMON_GNUPGHOME / $DMON_SIGN_KEY
#   keys.sh show     print the active key
# Private keys never leave $DMON_GNUPGHOME and are never committed (linux/out is git-ignored).
# Release keys belong on the release machine or in the CI secret store, not here.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"
export GNUPGHOME="$DMON_GNUPGHOME"
mkdir -p "$GNUPGHOME" "$DMON_OUT/keys/keyring"; chmod 700 "$GNUPGHOME"

case "${1:-show}" in
  dev)
    if [[ -s $DMON_OUT/keys/fingerprint ]]; then note "development key exists: $(<"$DMON_OUT/keys/fingerprint")"; else
      fpr=$(gpg --batch --status-fd 1 --pinentry-mode loopback --passphrase '' --quick-generate-key \
        "Dmon Linux Development Key (NOT FOR RELEASE) <dev@dmon.invalid>" ed25519 sign 1y |
        awk '$2 == "KEY_CREATED" {print $4}')
      [[ $fpr =~ ^[A-F0-9]{40}$ ]] || die "could not identify the generated development key"
      printf '%s\n' "$fpr" > "$DMON_OUT/keys/fingerprint"
      say "created development key $(<"$DMON_OUT/keys/fingerprint")"
    fi
    "$0" export ;;
  export)
    fpr="$(sign_key)"
    gpg --batch --export "$fpr" > "$DMON_OUT/keys/keyring/dmon.gpg"
    [[ -s $DMON_OUT/keys/keyring/dmon.gpg ]] || die "key $fpr not found in $GNUPGHOME"
    printf '%s:4:\n' "$fpr" > "$DMON_OUT/keys/keyring/dmon-trusted"
    : > "$DMON_OUT/keys/keyring/dmon-revoked"
    [[ -f $DMON_ROOT/linux/keyring/dmon-revoked ]] && cat "$DMON_ROOT/linux/keyring/dmon-revoked" >> "$DMON_OUT/keys/keyring/dmon-revoked"
    say "public keyring -> $DMON_OUT/keys/keyring (key $fpr)" ;;
  show) gpg --list-keys "$(sign_key)" ;;
  *) die "usage: keys.sh dev|export|show" ;;
esac
