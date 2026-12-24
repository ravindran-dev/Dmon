#!/bin/sh
# Select an area of the screen, read the text in it and copy it. A toast then
# shows the text and can translate it. Nothing leaves this computer.
set -u
run="$(dirname "$0")/dmon-run.sh"
umask 077
say() { notify-send -a "Text grab" -t 6000 "$1" "$2"; }

command -v tesseract >/dev/null || { say "Text grab needs Tesseract" "sudo pacman -S tesseract tesseract-data-eng"; exit 1; }
# every installed language; Arch adds Afrikaans to any Tesseract, which only
# costs accuracy next to a language someone chose
languages="${DMON_OCR_LANGS:-}"
if [ -z "$languages" ]; then
  languages="$(tesseract --list-langs 2>/dev/null | sed '1d; /^osd$/d; /^equ$/d; /^afr$/d' | paste -sd+ -)"
fi
[ -n "$languages" ] || { say "No reading language installed" "sudo pacman -S tesseract-data-eng"; exit 1; }

area="$(slurp 2>/dev/null)" || exit 0
work="$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/dmon-text.XXXXXXXX")" || exit 1
trap 'rm -rf -- "$work"' EXIT
grim -t png -g "$area" "$work/area.png" && [ -s "$work/area.png" ] || { say "Couldn't read the screen" "Try again."; exit 1; }
# screen text is about 100 dpi; Tesseract expects 300
picture="$work/area.png"
if command -v magick >/dev/null &&
   magick "$work/area.png" -colorspace Gray -resize 300% "$work/large.png" 2>/dev/null; then
  picture="$work/large.png"
fi
OMP_THREAD_LIMIT=2 tesseract "$picture" "$work/text" -l "$languages" --psm 6 >/dev/null 2>&1
# without the form feed and the empty lines around the text
tr -d '\f' < "$work/text.txt" 2>/dev/null | sed -e 's/[[:space:]]*$//' -e '/./,$!d' > "$work/clean.txt"
if ! grep -q '[^[:space:]]' "$work/clean.txt" 2>/dev/null; then
  say "No text found" "Select the text a little more closely."
  exit 0
fi
printf '%s' "$(cat "$work/clean.txt")" | wl-copy --type text/plain || { say "Couldn't copy the text" ""; exit 1; }
"$run" text-toast < "$work/clean.txt" >/dev/null 2>&1
