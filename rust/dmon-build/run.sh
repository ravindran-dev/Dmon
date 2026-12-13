#!/usr/bin/env bash
# Build dmon-build if needed and run it: run.sh <command> [args...]
# Under sudo the compiler still runs as the person who called sudo.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
program="$here/target/release/dmon-build"
build="$(printf '%q ' cargo build --release --locked --quiet --manifest-path "$here/Cargo.toml" --target-dir "$here/target")"
build="if command -v cargo >/dev/null; then $build; fi"
if ((EUID != 0)); then
  bash -c "$build" >&2
elif [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]]; then
  # a login shell finds a toolchain in the user's home as well
  runuser -l "$SUDO_USER" -s /bin/bash -c "$build" >&2
fi
[[ -x $program ]] || { echo "build it first, as your own user (needs cargo): $here/run.sh --version" >&2; exit 1; }
exec "$program" "$@"
