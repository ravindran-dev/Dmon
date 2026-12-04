#!/bin/sh
# Runs on swayidle's "resume" event (lid reopen / any wake).
#
# Root cause of the black-screen-after-resume bug this works around: the
# panel is eDP-1 on i915 (confirmed via /sys/class/drm - the discrete nouveau
# GPU only owns an unused HDMI port, so it isn't the culprit). A plain
# `swaymsg output * power on` can silently no-op if sway's internal model
# already believes the output is "on" (it just never got the memo that the
# panel's backlight power actually went off) - forcing power off, then on,
# guarantees a real DPMS transition instead of a no-op.
swaymsg 'output * power off'
sleep 0.3
swaymsg 'output * power on'

# Restore whatever brightness was active before sleep - some panels reset to a
# low default across resume.
/home/ravi/.config/sway/brightness.sh restore >/dev/null 2>&1

# Re-apply saved wallpaper (awww-daemon --no-cache can reset to 000000 across DPMS/sleep).
python3 "$HOME/.config/sway/wallpaper/wallpaper.py" restore >/dev/null 2>&1 &
