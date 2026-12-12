#!/usr/bin/env bash
# Build dmon-build if needed and run it: run.sh <command> [args...]
# Under sudo the compiler still runs as the person who called sudo.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
program="$here/target/release/dmon-build"
build=(cargo build --release --locked --quiet --manifest-path "$here/Cargo.toml" --target-dir "$here/target")
if ((EUID != 0)); then
  if command -v cargo >/dev/null; then "${build[@]}" >&2; fi
elif [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]]; then
  runuser -l "$SUDO_USER" -s /bin/bash -c "$(printf '%q ' "${build[@]}")" >&2
fi
[[ -x $program ]] || { echo "build it first, as your own user: $here/run.sh --version" >&2; exit 1; }
exec "$program" "$@"
