#!/usr/bin/env bash
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
"$here/../../rust/dmon-build/run.sh" greeter "$stage" "$@"
sddm-greeter-qt6 --test-mode --theme "$stage"
