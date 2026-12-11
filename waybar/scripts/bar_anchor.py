#!/usr/bin/env python3
"""Locate the active output and estimate button centers from Dmon's bar layout."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
import socket
import struct
import subprocess
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Pango", "1.0")
from gi.repository import Gtk, Pango  # noqa: E402

RUN = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
IGNORE_PREFIXES = ("lo", "veth", "docker", "br-", "virbr", "p2p-")

_PANGO_CTX = None
_FONT_DESCS = {}


def _text_width(text, weight=""):
    global _PANGO_CTX
    if _PANGO_CTX is None:
        win = Gtk.OffscreenWindow()
        lbl = Gtk.Label()
        win.add(lbl)
        _PANGO_CTX = lbl.get_pango_context()
    desc = _FONT_DESCS.get(weight)
    if desc is None:
        spec = f"JetBrainsMono Nerd Font {weight} 13px".strip() if weight else "JetBrainsMono Nerd Font 13px"
        desc = Pango.FontDescription.from_string(spec)
        _FONT_DESCS[weight] = desc
    layout = Pango.Layout(_PANGO_CTX)
    layout.set_font_description(desc)
    layout.set_text(text, -1)
    return layout.get_pixel_size()[0]


def _read_str(path):
    try:
        with open(path, "r", encoding="utf-8") as f:
            return f.read().strip()
    except OSError:
        return ""


def _ipc_query(message_type):
    sock_path = os.environ.get("SWAYSOCK")
    if not sock_path:
        return []
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(0.15)
            sock.connect(sock_path)
            sock.sendall(b"i3-ipc" + struct.pack("<II", 0, message_type))
            with sock.makefile("rb") as response:
                magic, length, kind = struct.unpack("<6sII", response.read(14))
                if magic != b"i3-ipc" or kind != message_type:
                    return []
                return json.loads(response.read(length))
    except (OSError, ValueError, struct.error):
        return []


def _ipc_list(message_type):
    data = _ipc_query(message_type)
    return data if isinstance(data, list) else []


def active_output(name=None):
    outputs = [out for out in _ipc_list(3) if out.get("active") and out.get("rect")]
    requested = name or os.environ.get("WAYBAR_OUTPUT_NAME")
    if requested:
        for out in outputs:
            if out.get("name") == requested:
                return out
    return next((out for out in outputs if out.get("focused")), outputs[0] if outputs else None)


def _media_text():
    cached = _read_str(os.path.join(RUN, "graphite-bar-media.txt"))
    if cached:
        return cached
    try:
        status = subprocess.check_output(
            ["playerctl", "status"], stderr=subprocess.DEVNULL, text=True, timeout=0.25
        ).strip()
        if status in ("Playing", "Paused"):
            title = subprocess.check_output(
                ["playerctl", "metadata", "--format", "{{title}} — {{artist}}"],
                stderr=subprocess.DEVNULL, text=True, timeout=0.25,
            ).strip(" —")
            if len(title) > 20:
                title = title[:19] + "…"
            if title:
                return f"▁▁▁▁▁▁▁▁  {title}"
    except (OSError, subprocess.SubprocessError):
        pass
    return "▁▁▁▁▁▁▁▁"


def _left_positions(extent):
    x = (extent["x"] if extent else 10.0) + 1.0
    # Dmon monogram (18 px), horizontal padding (20 px), margin and module gap.
    x += 18.0 + 20.0 + 2.0 + 4.0
    # #workspaces: padding-left 6, each button min-width 22, padding 0 7, margin-right 3
    x += 6.0
    for ws in _ipc_list(1) or [{"name": "1"}]:
        bw = max(22.0, _text_width(str(ws.get("name", "1"))))
        x += bw + 14.0 + 3.0
    x += 4.0  # bar spacing

    # #custom-media: padding 0 11, border 1 -> +24, margin-right 6
    media_w = _text_width(_media_text()) + 24.0
    media_cx = x + media_w / 2.0
    x += media_w + 6.0 + 4.0  # margin-right 6 + bar spacing 4

    # #ai-usage: margin-left 6, padding 0 3, border 1 -> starts inside at +10
    x += 6.0 + 1.0 + 3.0
    # Each AI button is 26 px wide with a 1 px horizontal margin on each side.
    return {
        "media": media_cx,
        "ai-claude": x + 14.0,
        "ai-codex": x + 28.0 + 14.0,
        "ai-antigravity": x + 56.0 + 14.0,
        "ai-all": x + 42.0,
    }


def _probe_pulseaudio():
    try:
        mute = subprocess.check_output(
            ["pactl", "get-sink-mute", "@DEFAULT_SINK@"],
            stderr=subprocess.DEVNULL, text=True, timeout=0.35,
        )
        if "yes" in mute.lower():
            return "\U000F075F mute"
        vol = subprocess.check_output(
            ["pactl", "get-sink-volume", "@DEFAULT_SINK@"],
            stderr=subprocess.DEVNULL, text=True, timeout=0.35,
        )
        for tok in vol.split():
            if tok.endswith("%") and tok[:-1].isdigit():
                return f"\U000F057E {tok}"
    except (OSError, subprocess.SubprocessError):
        pass
    return "\U000F057E 50%"


def _probe_network():
    iface = None
    try:
        with open("/proc/net/route", "r", encoding="utf-8") as f:
            for line in f.readlines()[1:]:
                p = line.split()
                if len(p) >= 8 and p[1] == "00000000" and (int(p[3], 16) & 0x1):
                    iface = p[0]
                    break
    except OSError:
        pass
    if not iface:
        try:
            for name in sorted(os.listdir("/sys/class/net")):
                if not name.startswith(IGNORE_PREFIXES) and _read_str(f"/sys/class/net/{name}/operstate") == "up":
                    iface = name
                    break
        except OSError:
            pass
    if not iface:
        return "\U000F092E offline"
    if os.path.isdir(f"/sys/class/net/{iface}/wireless"):
        try:
            ssid = subprocess.check_output(
                ["iwgetid", iface, "-r"], stderr=subprocess.DEVNULL, text=True, timeout=0.35
            ).strip()
            if ssid:
                return f"\U000F0928 {ssid}"
        except (OSError, subprocess.SubprocessError):
            pass
        return "\U000F0928 wifi"
    return "\U000F0200 wired"


def _probe_hotspot():
    if os.path.exists("/run/graphite-hotspot/active"):
        return "\U000F0002 on"
    try:
        out = subprocess.check_output(
            ["nmcli", "-t", "-e", "no", "-f", "NAME", "connection", "show", "--active"],
            stderr=subprocess.DEVNULL, text=True, timeout=0.35,
        )
        if "Waybar-Hotspot" in out.splitlines():
            return "\U000F0002 on"
    except (OSError, subprocess.SubprocessError):
        pass
    return "\U000F0002 off"


def _probe_bluetooth():
    try:
        show = subprocess.check_output(
            ["bluetoothctl", "show"], stderr=subprocess.DEVNULL, text=True, timeout=0.35
        )
        if "Powered: yes" not in show:
            return "\U000F00B2 off"
        devs = subprocess.check_output(
            ["bluetoothctl", "devices", "Connected"], stderr=subprocess.DEVNULL, text=True, timeout=0.35
        ).strip().splitlines()
        if devs:
            parts = devs[0].split(" ", 2)
            if len(parts) == 3:
                return f"\U000F00B1 {parts[2]}"
        return "\U000F00AF on"
    except (OSError, subprocess.SubprocessError):
        return "\U000F00AF on"


def _probe_memory():
    try:
        info = {}
        with open("/proc/meminfo", "r", encoding="utf-8") as f:
            for line in f:
                k, v = line.split(":", 1)
                info[k] = int(v.strip().split()[0])
                if "MemTotal" in info and "MemAvailable" in info:
                    break
        pct = round((1.0 - info["MemAvailable"] / info["MemTotal"]) * 100.0)
        return f"\U000F035B {pct}%"
    except (OSError, ValueError, KeyError, ZeroDivisionError):
        return "\U000F035B 40%"


def _has_nvidia():
    try:
        devices = os.listdir("/sys/bus/pci/devices")
    except OSError:
        return False
    for name in devices:
        base = os.path.join("/sys/bus/pci/devices", name)
        if _read_str(os.path.join(base, "vendor")) == "0x10de" and \
                _read_str(os.path.join(base, "class")).startswith("0x03"):
            return True
    return False


def _probe_gpu():
    """Text of the GPU module, or "" when the computer has no NVIDIA GPU (module hidden)."""
    if not _has_nvidia():
        return ""
    cached = _read_str(os.path.join(RUN, "graphite-bar-gpu.txt"))
    if cached:
        return cached
    return "\U000F08AE n/a"


def _battery_dir():
    try:
        names = sorted(n for n in os.listdir("/sys/class/power_supply") if n.startswith("BAT"))
    except OSError:
        return ""
    return os.path.join("/sys/class/power_supply", names[0]) if names else ""


def _module_w(text, inset):
    """Width of a bar module; hidden (empty) modules take no space."""
    return _text_width(text) + inset if text else 0.0


def _probe_battery():
    """Text of the battery module, or "" on computers without a battery (module hidden)."""
    bat = _battery_dir()
    if not bat:
        return ""
    cap = _read_str(os.path.join(bat, "capacity")) or "80"
    st = _read_str(os.path.join(bat, "status"))
    if st == "Charging":
        return f"\U000F140B \U000F0079 {cap}%"
    if st == "Not charging":
        return f"\U000F06A5 {cap}%"
    return f"\U000F0079 {cap}%"


def _right_positions(screen_w, extent, button_key):
    rx = (extent["x"] + extent["width"] if extent else screen_w - 10.0) - 1.0

    # Right-side groups have 2 px padding and a 1 px border on each side.
    group_edge = 3.0
    control_inset = 18.0  # 8 px padding and 1 px margin on either side
    group_gap = 4.0

    rx -= 4.0 + group_edge  # right margin and inner edge of the session group
    power_w = max(16.0, _text_width("\U000F0425")) + control_inset
    power_cx = rx - power_w / 2.0
    out = {"power": power_cx}
    if button_key in out:
        return out

    rx -= power_w + group_edge + group_gap

    if button_key == "gpu":
        sx = rx - group_edge
        bat_w = _module_w(_probe_battery(), control_inset)
        ppd_w = 16.0 + control_inset
        gpu_w = _module_w(_probe_gpu(), control_inset)
        out["gpu"] = sx - bat_w - ppd_w - gpu_w / 2.0
        return out

    sys_w = (
        _module_w("\U000F0EE0 15%", control_inset)
        + _module_w(_probe_memory(), control_inset)
        + _module_w(_probe_gpu(), control_inset)
        + 16.0 + control_inset
        + _module_w(_probe_battery(), control_inset)
        + 2 * group_edge
    )
    rx -= sys_w + group_gap + group_edge

    with ThreadPoolExecutor(max_workers=4) as executor:
        items = (("bluetooth", _probe_bluetooth), ("hotspot", _probe_hotspot),
                 ("wifi", _probe_network), ("volume", _probe_pulseaudio))
        futures = [(key, executor.submit(probe)) for key, probe in items]
        for key, future in futures:
            mw = _text_width(future.result()) + control_inset
            out[key] = rx - mw / 2.0
            rx -= mw
            if key == button_key:
                break
    return out


def resolve_button_key(script_path=None, anchor_key=None):
    name = os.path.splitext(os.path.basename(script_path or sys.argv[0] or ""))[0]
    if name == "ai_usage_popup":
        if anchor_key in ("claude", "codex", "antigravity"):
            return f"ai-{anchor_key}"
        return "ai-all"
    mapping = {
        "wifi_popup": "wifi",
        "bluetooth_popup": "bluetooth",
        "volume_popup": "volume",
        "calendar_popup": "calendar",
        "hotspot_popup": "hotspot",
        "media_popup": "media",
        "power_popup": "power",
        "netspeed_popup": "wifi",
        "gpu_popup": "gpu",
    }
    return mapping.get(name)


def button_center_x(button_key, screen_w=1920, *, extent=None):
    if not button_key:
        return None
    if button_key == "calendar":
        center = extent["x"] + extent["width"] / 2 if extent else screen_w / 2
        # The clock occupies the right half of the center group. The width
        # of the leading window label determines how far to offset it.
        tree = _ipc_query(4)
        pending = [tree] if isinstance(tree, dict) else []
        title = ""
        while pending:
            node = pending.pop()
            if node.get("focused") and node.get("type") in ("con", "floating_con"):
                title = node.get("name") or ""
                break
            pending.extend(node.get("nodes", []) + node.get("floating_nodes", []))
        if len(title) > 26:  # Same display limit as window-title.py.
            title = title[:25] + "…"
        label_width = _text_width(f"󰖯 {title}".rstrip()) + 26  # CSS padding, divider, and margin
        return center + label_width / 2
    if button_key == "media" or button_key.startswith("ai-"):
        return _left_positions(extent).get(button_key)
    return _right_positions(screen_w, extent, button_key).get(button_key)
