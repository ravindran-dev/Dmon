#!/bin/sh
# Capture a screenshot with grim (+ slurp for area) and show the Dmon Capture
# interactive toast with clickable Copy and Delete buttons.
set -u

mode="${1:-full}"
dir="$HOME/Pictures"
umask 077

save_capture() {
  prefix="$1"
  shift
  mkdir -p "$dir" || return 1
  file="$(mktemp "$dir/$prefix-$(date +%F-%H-%M-%S)-XXXXXX.png")" || return 1
  if ! grim "$@" "$file" || [ ! -s "$file" ]; then
    rm -f -- "$file"
    return 1
  fi
}

shutter() {
  shutter_sound="/usr/share/sounds/freedesktop/stereo/camera-shutter.oga"
  [ -r "$shutter_sound" ] || return 0
  shutter_enabled="$(python3 - <<'PY' 2>/dev/null || echo true
import os, pathlib, tomllib
cfg = pathlib.Path(os.environ.get("XDG_CONFIG_HOME") or (pathlib.Path.home() / ".config")) / "dmon/config.toml"
try:
    data = tomllib.loads(cfg.read_text()) if cfg.exists() else {}
    val = data.get("sound", {}).get("screenshot", True)
    print("true" if val is not False else "false")
except Exception:
    print("true")
PY
)"
  [ "$shutter_enabled" = "true" ] || return 0
  shutter_player="$(command -v pw-play || command -v paplay || true)"
  [ -n "$shutter_player" ] || return 0
  "$shutter_player" "$shutter_sound" >/dev/null 2>&1 &
}

case "$mode" in
  full)
    save_capture screenshot || exit 1
    wl-copy --type image/png < "$file" || exit 1
    shutter
    ;;
  area)
    geom="$(slurp 2>/dev/null)" || exit 0
    save_capture area -g "$geom" || exit 1
    shutter
    ;;
  area-copy)
    geom="$(slurp 2>/dev/null)" || exit 0
    save_capture area -g "$geom" || exit 1
    shutter
    wl-copy --type image/png < "$file" || exit 1
    ;;
  clip)
    geom="$(slurp 2>/dev/null)" || exit 0
    file="$(mktemp "${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/dmon-screenshot.XXXXXXXX")" || exit 1
    trap 'rm -f -- "$file"' EXIT
    grim -t png -g "$geom" "$file" && [ -s "$file" ] || exit 1
    wl-copy --type image/png < "$file" || exit 1
    shutter
    notify-send -a "Screenshot" -t 2500 "Screenshot copied" "Copied selection to clipboard"
    exit 0
    ;;
  *)
    exit 1
    ;;
esac

python3 "$(dirname "$0")/screenshot-toast.py" "$file" >/dev/null 2>&1 &
