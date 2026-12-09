#!/usr/bin/env bash
# GRAPHITE · NVIDIA hybrid-GPU support (separate from the theme on purpose).
# Installs user-space pieces only; prints the one root step (session entry).
# Undo: rm ~/.config/sway/nvidia.conf and rerun ../install-dmon.sh
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CFG="$HOME/.config"; W="$CFG/sway/waybar"

install -Dm755 "$HERE/swayfx-session"  "$HOME/.local/bin/swayfx-session"
install -Dm755 "$HERE/nvidia-offload"  "$HOME/.local/bin/nvidia-offload"
install -Dm644 "$HERE/nvidia.conf"     "$CFG/sway/nvidia.conf"
install -Dm755 "$HERE/../waybar/scripts/gpu-status.py"   "$W/scripts/gpu-status.py"
[[ -f $CFG/sway/gpu.env ]] || printf '# hybrid (battery, dGPU sleeps) | external (HDMI on dGPU works)\nGRAPHITE_GPU_MODE=hybrid\n' > "$CFG/sway/gpu.env"
echo "  installed swayfx-session, nvidia-offload, nvidia.conf, gpu-status.py"

# Waybar module, injected into the deployed sway bar only (idempotent)
if [[ -f $W/config ]] && ! grep -q '"custom/gpu"' "$W/config"; then
  cp "$W/config" "$W/config.pre-nvidia"
  # inside group/system (before cpu) when the bar uses groups, else top level
  jq '(if ."group/system" then ."group/system".modules |= (index("cpu") as $i | if $i then .[:$i] + ["custom/gpu"] + .[$i:] else ["custom/gpu"] + . end)
       else ."modules-right" |= (index("cpu") as $i | if $i then .[:$i] + ["custom/gpu"] + .[$i:] else . + ["custom/gpu"] end) end)
      | ."custom/gpu" = {"exec": "$HOME/.config/sway/waybar/scripts/gpu-status.py", "return-type": "json",
                         "interval": 3, "signal": 11, "tooltip": true,
                         "on-click": "$HOME/.config/sway/waybar/scripts/popup.sh gpu",
                         "on-click-right": "python3 $HOME/.config/sway/waybar/scripts/gpu-status.py --toggle"}' \
     "$W/config.pre-nvidia" > "$W/config"
  echo "  waybar: custom/gpu added before cpu"
fi
if [[ -f $W/style.css ]] && ! grep -q '#custom-gpu' "$W/style.css"; then
  cat >> "$W/style.css" <<'CSS'

/* ---- NVIDIA dGPU (nvidia/install-nvidia.sh) ----------------------- */
/* segment styling comes from the grouped-pill rules; state by luminance */
#custom-gpu.suspended { color: #55555a; }
#custom-gpu.busy      { color: #e4e4e6; }
CSS
fi

pid="$(pgrep -xo sway || true)"
if [[ -n ${GRAPHITE_NO_RELOAD:-} ]]; then
  :  # install-dmon.sh reloads once at the end
elif [[ -n ${SWAYSOCK:-} && "$(sway --version | awk '{print $3}')" != "$(swaymsg -t get_version | jq -r .human_readable)"* ]]; then
  echo "  running sway differs from the installed binary (swayfx installed?) - log out and back in instead of reloading"
elif [[ -n ${SWAYSOCK:-} ]]; then
  if sway --validate -c "$CFG/sway/config" 2>&1 | grep -q ERROR; then
    echo "  config errors - not reloading"; sway --validate -c "$CFG/sway/config" 2>&1 | grep ERROR
  else
    swaymsg reload >/dev/null && echo "  sway reloaded"
  fi
fi

SESSION_FILE="$CFG/sway/swayfx-graphite.desktop"
sed "s|/home/ravi|$HOME|g" "$HERE/swayfx-graphite.desktop" > "$SESSION_FILE"
if [[ ${GRAPHITE_SUDO_OK:-} == 1 ]]; then
  sudo install -Dm644 "$SESSION_FILE" /usr/share/wayland-sessions/swayfx-graphite.desktop
  echo "  login-menu session installed"
fi

cat <<MSG

  Root step (once, if not done) - add the hybrid-GPU session to the login menu:
    sudo install -Dm644 $SESSION_FILE /usr/share/wayland-sessions/swayfx-graphite.desktop

  Then log out and pick "Dmon Desktop (SwayFX · hybrid GPU)".
  Run apps on the RTX:  nvidia-offload <cmd>   ·   \$mod+g (launcher)   ·   \$mod+Shift+Return (terminal)
MSG
