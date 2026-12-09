#!/usr/bin/env python3
"""Dmon external device monitor.

Watches udev hardware events (USB drives, mice, keyboards, controllers, audio,
phones, Bluetooth peripherals) and wired Ethernet carrier transitions, and shows
a bottom-right Dmon confirmation toast via launch-toast.py.
"""
from __future__ import annotations

import fcntl
import os
from pathlib import Path
import re
import selectors
import shutil
import subprocess
import sys
import time

RUNTIME_DIR = Path(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/runtime-{os.getuid()}")
LOCK_FILE = RUNTIME_DIR / "dmon-device-monitor.lock"
TOAST = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "sway" / "launch-toast.py"

COALESCE_SEC = 0.85
NET_POLL_SEC = 1.0
_USB_PORT_RE = re.compile(r"/usb\d+/([^/]+)")
_IGNORE_NET_PREFIXES = ("lo", "veth", "docker", "br-", "virbr", "tun", "tap", "wg", "tailscale")


def clean_label(raw: str) -> str:
    """Decode udev \\x20 escapes and normalize underscores/spaces."""
    if not raw:
        return ""
    text = re.sub(r"\\x([0-9a-fA-F]{2})", lambda m: chr(int(m.group(1), 16)), raw)
    return " ".join(text.replace("_", " ").split()).strip()


def usb_port_key(devpath: str) -> str | None:
    """Extract the root physical USB hub-port identifier (e.g. '1-2') from DEVPATH."""
    m = _USB_PORT_RE.search(devpath or "")
    if not m:
        return None
    seg = m.group(1)
    # Nested ports under an external hub look like /usb1/1-2/1-2.1; walk deeper if present
    parts = [p for p in devpath.split("/") if p]
    for idx, part in enumerate(parts):
        if part.startswith("usb") and part[3:].isdigit():
            deepest = None
            for nxt in parts[idx + 1:]:
                if ":" in nxt or not re.fullmatch(r"\d+-\d+(?:\.\d+)*", nxt):
                    break
                deepest = nxt
            return deepest or seg
    return seg


def _sysfs_text(path: Path) -> str:
    try:
        return path.read_text().strip()
    except OSError:
        return ""


def _usb_classes(devpath: str, props: dict[str, str], sys_root: Path = Path("/sys")) -> set[str]:
    classes: set[str] = set()
    ifaces = props.get("ID_USB_INTERFACES", "")
    for m in re.finditer(r":([0-9a-fA-F]{2})", ifaces):
        classes.add(m.group(1).lower())
    if devpath:
        usb_dir = sys_root / devpath.lstrip("/")
        bdev = _sysfs_text(usb_dir / "bDeviceClass")
        if bdev:
            classes.add(bdev.lower())
        try:
            for child in usb_dir.iterdir():
                if ":" in child.name:
                    bc = _sysfs_text(child / "bInterfaceClass")
                    if bc:
                        classes.add(bc.lower())
        except OSError:
            pass
    return classes


def _device_name(props: dict[str, str], fallback: str, sys_root: Path = Path("/sys")) -> str:
    for key in ("ID_FS_LABEL", "ID_MODEL_FROM_DATABASE", "ID_MODEL", "ID_USB_MODEL", "NAME", "HID_NAME"):
        val = clean_label(props.get(key, "").strip('"'))
        if val and val.lower() not in ("unknown", "usb device"):
            vendor = clean_label(props.get("ID_VENDOR_FROM_DATABASE") or props.get("ID_VENDOR") or "")
            if vendor and key == "ID_MODEL" and vendor.lower() not in val.lower() and len(vendor) <= 16:
                return f"{vendor} {val}"
            return val
    devpath = props.get("DEVPATH", "")
    if devpath:
        sys_dir = sys_root / devpath.lstrip("/")
        for candidate in (sys_dir / "device/name", sys_dir / "name", sys_dir / "product"):
            val = clean_label(_sysfs_text(candidate))
            if val and val.lower() not in ("unknown", "usb device"):
                mfg = clean_label(_sysfs_text(sys_dir / "manufacturer"))
                if mfg and mfg.lower() not in val.lower() and len(mfg) <= 16:
                    return f"{mfg} {val}"
                return val
    vendor = clean_label(props.get("ID_VENDOR_FROM_DATABASE") or props.get("ID_VENDOR") or "")
    return f"{vendor} {fallback}".strip() if vendor else fallback


def classify_event(props: dict[str, str], sys_root: Path = Path("/sys")) -> tuple[str, int, str, str] | None:
    """Return (group_key, priority, title, icon) for notable external device events."""
    action = props.get("ACTION", "")
    if action not in ("add", "remove"):
        return None

    subsys = props.get("SUBSYSTEM", "")
    devpath = props.get("DEVPATH", "")
    devtype = props.get("DEVTYPE", "")
    port = usb_port_key(devpath)
    bus = props.get("ID_BUS", "")

    # Ignore internal laptop input devices and aggregate /dev/input/mice
    if subsys == "input":
        devname = props.get("DEVNAME", "")
        if devname == "/dev/input/mice" or (bus not in ("usb", "bluetooth") and not port):
            return None
        if not devname and not port:
            return None
        key = f"usb:{port}" if port else f"bt:{props.get('UNIQ') or props.get('PHYS') or props.get('NAME') or devpath}"
        if props.get("ID_INPUT_MOUSE") == "1":
            return key, 3, _device_name(props, "Mouse", sys_root), "input-mouse"
        if props.get("ID_INPUT_KEYBOARD") == "1":
            return key, 3, _device_name(props, "Keyboard", sys_root), "input-keyboard"
        if props.get("ID_INPUT_JOYSTICK") == "1":
            return key, 3, _device_name(props, "Controller", sys_root), "input-gaming"
        return None

    if subsys == "block":
        if bus != "usb" and not port:
            return None
        if devtype not in ("disk", "partition"):
            return None
        key = f"usb:{port}" if port else f"block:{props.get('DEVNAME') or devpath}"
        prio = 4 if (devtype == "partition" and props.get("ID_FS_LABEL")) else 2
        return key, prio, _device_name(props, "USB Drive", sys_root), "drive-removable-media"

    if subsys == "net":
        iface = props.get("INTERFACE", "")
        if not iface or iface.startswith(_IGNORE_NET_PREFIXES) or props.get("DEVTYPE") == "wlan":
            return None
        if not port and bus != "usb":
            return None
        key = f"usb:{port}" if port else f"net:{iface}"
        return key, 4, f"Ethernet ({iface})", "network-wired"

    if subsys == "sound":
        if bus != "usb" and not port:
            return None
        key = f"usb:{port}" if port else f"sound:{devpath}"
        return key, 3, _device_name(props, "USB Audio", sys_root), "audio-headphones"

    if subsys == "usb":
        if devtype != "usb_device" or not port:
            return None
        driver = props.get("DRIVER", "")
        classes = _usb_classes(devpath, props, sys_root)
        model_low = (props.get("ID_MODEL") or props.get("ID_MODEL_FROM_DATABASE") or "").lower()
        if driver == "hub" or "root hub" in model_low or "09" in classes:
            return None
        if props.get("ID_MTP_DEVICE") == "1" or props.get("ID_GPHOTO2") == "1":
            return f"usb:{port}", 2, _device_name(props, "Phone", sys_root), "phone"
        # HID (:03), Mass Storage (:08), and Audio (:01) are announced by input/block/sound
        # with their real device type and name; skip raw usb_device add to avoid duplicate popups.
        if action == "add" and classes & {"03", "08", "01"}:
            return None
        return f"usb:{port}", 1, _device_name(props, "USB Device", sys_root), "drive-harddisk-usb"

    return None


def wired_carriers(net_root: Path = Path("/sys/class/net")) -> dict[str, int]:
    """Read current carrier (0/1) for physical non-wireless Ethernet interfaces."""
    states: dict[str, int] = {}
    if not net_root.is_dir():
        return states
    for entry in net_root.iterdir():
        name = entry.name
        if name.startswith(_IGNORE_NET_PREFIXES):
            continue
        if not (entry / "device").exists() or (entry / "wireless").is_dir():
            continue
        try:
            carrier = int((entry / "carrier").read_text().strip())
        except (OSError, ValueError):
            carrier = 0
        states[name] = 1 if carrier else 0
    return states


def notify_device(title: str, status: str, icon: str, *, warn: bool = False) -> None:
    """Spawn launch-toast.py in instant confirmation mode."""
    if not TOAST.is_file() or not os.environ.get("WAYLAND_DISPLAY"):
        return
    argv = [
        "python3", str(TOAST), title,
        "--icon", icon,
        "--sub", status,
        "--done", status,
        "--instant",
        "--hold", "1.8",
        "--tone", "warn" if warn else "ok",
        "--timeout", "5.0",
    ]
    try:
        subprocess.Popen(
            argv,
            start_new_session=True,
            close_fds=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError:
        pass


class DeviceTracker:
    """Coalesces multi-event udev bursts and retains labels for unplug events."""

    def __init__(self, emit=notify_device, sys_root: Path = Path("/sys")):
        self.emit = emit
        self.sys_root = sys_root
        self.known: dict[str, tuple[int, str, str]] = {}
        self.pending: dict[tuple[str, str], tuple[float, int, str, str]] = {}

    def seed_from_export_db(self, db_text: str) -> None:
        cur: dict[str, str] = {}
        for line in db_text.splitlines() + [""]:
            if not line.strip():
                if cur:
                    cur["ACTION"] = "add"
                    info = classify_event(cur, self.sys_root)
                    if info:
                        key, prio, title, icon = info
                        prev = self.known.get(key)
                        if prev is None or prio > prev[0]:
                            self.known[key] = (prio, title, icon)
                    cur = {}
            elif line.startswith("E: ") and "=" in line[3:]:
                k, v = line[3:].split("=", 1)
                cur[k.strip()] = v.strip()

    def seed(self) -> None:
        try:
            out = subprocess.check_output(["udevadm", "info", "--export-db"], stderr=subprocess.DEVNULL, text=True, timeout=2.0)
            self.seed_from_export_db(out)
        except (OSError, subprocess.SubprocessError):
            pass

    def feed(self, props: dict[str, str], now: float | None = None) -> None:
        info = classify_event(props, self.sys_root)
        if not info:
            return
        now = time.monotonic() if now is None else now
        action = props["ACTION"]
        key, prio, title, icon = info
        if action == "add":
            prev = self.known.get(key)
            if prev is None or prio > prev[0]:
                self.known[key] = (prio, title, icon)
        else:
            cached = self.known.get(key)
            if cached and (prio <= 2 or title in ("Mouse", "Keyboard", "Controller", "USB Drive", "USB Audio", "USB Device")):
                _cprio, title, icon = cached
            elif not cached and prio == 1 and title == "USB Device":
                return

        pkey = (action, key)
        cur = self.pending.get(pkey)
        if cur is None or prio > cur[1]:
            due = cur[0] if cur is not None else now + COALESCE_SEC
            self.pending[pkey] = (due, prio, title, icon)

    def flush(self, now: float | None = None) -> None:
        now = time.monotonic() if now is None else now
        ready = [k for k, v in self.pending.items() if now >= v[0]]
        for pkey in ready:
            action, key = pkey
            _due, _prio, title, icon = self.pending.pop(pkey)
            if action == "add":
                self.emit(title, "Connected", icon, warn=False)
            else:
                self.known.pop(key, None)
                self.emit(title, "Disconnected", icon, warn=True)


def parse_udev_block(lines: list[str]) -> dict[str, str]:
    props: dict[str, str] = {}
    for line in lines:
        if "=" in line:
            k, v = line.split("=", 1)
            props[k.strip()] = v.strip()
    return props


def main() -> int:
    if not shutil.which("udevadm"):
        return 1
    RUNTIME_DIR.mkdir(parents=True, exist_ok=True)
    lock_fh = LOCK_FILE.open("w")
    try:
        fcntl.flock(lock_fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return 0

    proc = subprocess.Popen(
        [
            "udevadm", "monitor", "--udev", "--property",
            "--subsystem-match=usb",
            "--subsystem-match=block",
            "--subsystem-match=input",
            "--subsystem-match=net",
            "--subsystem-match=sound",
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        bufsize=1,
    )
    assert proc.stdout is not None
    sel = selectors.DefaultSelector()
    sel.register(proc.stdout, selectors.EVENT_READ)

    tracker = DeviceTracker()
    tracker.seed()
    carriers = wired_carriers()
    last_net_check = time.monotonic()
    buf: list[str] = []

    try:
        while proc.poll() is None:
            events = sel.select(timeout=0.1)
            now = time.monotonic()
            for _key, _mask in events:
                line = proc.stdout.readline()
                if not line:
                    break
                stripped = line.rstrip("\n")
                if not stripped:
                    if buf:
                        props = parse_udev_block(buf)
                        buf.clear()
                        tracker.feed(props, now)
                        if props.get("SUBSYSTEM") == "net":
                            last_net_check = 0.0
                elif "=" in stripped:
                    buf.append(stripped)
            tracker.flush(now)

            if now - last_net_check >= NET_POLL_SEC:
                last_net_check = now
                cur = wired_carriers()
                for iface, state in cur.items():
                    prev = carriers.get(iface)
                    if prev is not None and state != prev:
                        if state == 1:
                            notify_device(f"Ethernet ({iface})", "Connected", "network-wired", warn=False)
                        else:
                            notify_device(f"Ethernet ({iface})", "Disconnected", "network-wired", warn=True)
                carriers = cur
    finally:
        sel.close()
        proc.terminate()
    return 0


if __name__ == "__main__":
    sys.exit(main())
