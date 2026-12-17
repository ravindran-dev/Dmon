#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
output=${1:?Pass the output path for libdmon-files.so}
read -r -a flags <<< "$(pkg-config --cflags --libs gtk+-3.0 gmodule-2.0)"
mkdir -p -- "$(dirname -- "$output")"
"${CC:-cc}" -O2 -Wall -Wextra -Werror -shared -fPIC "$here/gtk-module.c" -o "$output" "${flags[@]}"
