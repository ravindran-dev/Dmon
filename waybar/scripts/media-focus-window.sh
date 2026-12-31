#!/bin/sh
# Focuses the sway window belonging to whichever app playerctl considers
# the current MPRIS player - bound to clicking the waybar media module.
#
# There's no direct "give me this player's window" API, so this chains two
# confirmed-working primitives: a D-Bus bus name -> owning PID
# (org.freedesktop.DBus.GetConnectionUnixProcessID, verified live against
# mako's own bus name), then PID -> window via sway's own `[pid=N] focus`
# criteria (sway's window tree carries each window's pid - confirmed live
# via `swaymsg -t get_tree`). Works for anything where the MPRIS-owning
# process is the same one that opened the window - true for browsers
# (Brave/Chromium own their window and their MPRIS service from the same
# main process) and Spotify.
#
# playerctl's {{playerName}} format field isn't guaranteed to be the exact
# D-Bus bus-name suffix for every player (confirmed only against mako,
# which isn't itself an MPRIS player - never verified against a real
# multi-instance case like a browser's org.mpris.MediaPlayer2.chromium.
# instanceNNNNN naming), so this tries the literal name first and falls
# back to matching any live org.mpris.MediaPlayer2.* bus name that
# contains it, rather than assuming they're always identical.
set -eu

selected="${1:-}"
player="$selected"
if [ -z "$player" ]; then
    player="$(playerctl metadata --format '{{playerName}}' 2>/dev/null || true)"
fi
if [ -z "$player" ]; then
    notify-send -t 1500 -a "Now Playing" "No active player" "Nothing is currently playing." 2>/dev/null || true
    exit 0
fi

case "$player" in
    dmon_phone|kdeconnect*)
        identity="$(playerctl -p "$player" metadata --format '{{xesam:artist}}' 2>/dev/null || true)"
        id_name="$(busctl --user get-property "org.mpris.MediaPlayer2.$player" /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2 Identity 2>/dev/null || true)"
        if printf '%s %s' "$identity" "$id_name" | grep -iq 'hertix\|ythub'; then
            sync_file="${XDG_STATE_HOME:-$HOME/.local/state}/dmon-plus/hertix-sync.json"
            track_path=""
            song_title=""
            if [ -f "$sync_file" ]; then
                track_path="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("path") or "")' "$sync_file" 2>/dev/null || true)"
                song_title="$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("title") or "")' "$sync_file" 2>/dev/null || true)"
            fi
            if [ -z "$song_title" ]; then
                song_title="$(playerctl -p "$player" metadata --format '{{xesam:title}}' 2>/dev/null || true)"
            fi
            if [ -n "$track_path" ] && [ -f "$track_path" ]; then
                playerctl -p "$player" pause 2>/dev/null || true
                if swaymsg '[title="(?i)hertix"] focus' 2>/dev/null | grep -q '"success": *true'; then
                    exit 0
                fi
                if [ -f "$HOME/Hertix/hertix-tui.py" ]; then
                    nohup kitty --title "Hertix" python3 "$HOME/Hertix/hertix-tui.py" "$track_path" >/dev/null 2>&1 &
                    exit 0
                fi
            else
                notify-send -t 3000 -a "Hertix" "Song not in Hertix TUI" \
                    "${song_title:-This song} is not present in your PC Hertix library." 2>/dev/null || true
                exit 0
            fi
        fi
        playerctl -p "$player" play-pause 2>/dev/null || true
        exit 0
        ;;
esac

bus_name="org.mpris.MediaPlayer2.$player"
if [ -z "$selected" ] && ! busctl --user status "$bus_name" >/dev/null 2>&1; then
    bus_name="$(busctl --user list 2>/dev/null \
        | awk '{print $1}' \
        | grep -F "org.mpris.MediaPlayer2." \
        | grep -F "$player" \
        | head -1)"
fi

if [ -z "$bus_name" ]; then
    notify-send -t 2000 -a "Now Playing" "Couldn't find that app's window" \
        "playerctl reports \"$player\" but no matching D-Bus service was found." 2>/dev/null || true
    exit 0
fi

pid="$(busctl --user call org.freedesktop.DBus /org/freedesktop/DBus \
  org.freedesktop.DBus GetConnectionUnixProcessID s \
  "$bus_name" 2>/dev/null | awk '{print $2}')"

if [ -z "$pid" ]; then
    notify-send -t 2000 -a "Now Playing" "Couldn't find that app's window" \
        "No process owns $bus_name." 2>/dev/null || true
    exit 0
fi

cur="$pid"
focused=0
while [ -n "$cur" ] && [ "$cur" -gt 1 ] 2>/dev/null; do
    if swaymsg "[pid=$cur] focus" 2>/dev/null | grep -q '"success": *true'; then
        focused=1
        break
    fi
    cur="$(ps -o ppid= -p "$cur" 2>/dev/null | tr -d ' ' || true)"
done

if [ "$focused" -eq 0 ]; then
    notify-send -t 2000 -a "Now Playing" "Couldn't focus that window" \
        "$player (pid $pid) has no visible sway window." 2>/dev/null || true
fi
