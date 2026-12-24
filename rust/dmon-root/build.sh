#!/usr/bin/env bash
# Build the two root helpers and print the folder they are in. Under sudo the
# compiler still runs as the person who called sudo, never as root.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
build=(cargo build --release --locked --quiet --manifest-path "$here/Cargo.toml" --target-dir "$here/target")
if ((EUID != 0)); then
  "${build[@]}" >&2
elif [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]]; then
  # a login shell finds a toolchain in the user's home as well
  runuser -l "$SUDO_USER" -s /bin/bash -c "$(printf '%q ' "${build[@]}")" >&2
elif [[ ! -x $here/target/release/graphite-powerd || ! -x $here/target/release/dmon-gpu-control || ! -x $here/target/release/dmon-restore ]]; then
  echo "build the helpers first, as your own user: $here/build.sh" >&2
  exit 1
fi
printf '%s\n' "$here/target/release"
