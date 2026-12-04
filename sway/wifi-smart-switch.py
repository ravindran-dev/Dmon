#!/usr/bin/env python3
"""GRAPHITE smart Wi-Fi failover daemon.

Keeps your current Wi-Fi untouched as long as it has real internet access.
If the active Wi-Fi loses internet (limited/portal/offline) while another saved,
autoconnect-enabled Wi-Fi network is visible with good signal, automatically
switches to the strongest saved candidate (with cooldown to prevent flapping).
"""
import fcntl
import os
import pathlib
import subprocess
import sys
import time
import urllib.request

RUNTIME_DIR = pathlib.Path(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/runtime-{os.getuid()}")
LOCK_FILE = RUNTIME_DIR / "graphite-wifi-smart.lock"

CHECK_INTERVAL = 20
FAILS_BEFORE_SWITCH = 2
COOLDOWN_SEC = 180
# (url, expected status, text the body must contain) - a captive portal answers
# with its own page or a redirect, which must not count as internet
PROBES = (
    ("http://nmcheck.gnome.org/check_network_status.txt", 200, b"NetworkManager is online"),
    ("http://connectivitycheck.gstatic.com/generate_204", 204, b""),
)
SAVER_FLAG = RUNTIME_DIR / "graphite-saver"
HOTSPOT_ACTIVE = pathlib.Path("/run/graphite-hotspot/active")


def _run(cmd: list[str], timeout: int = 8) -> tuple[int, str]:
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        return p.returncode, p.stdout.strip()
    except Exception:
        return 1, ""


def _active_wifi() -> tuple[str | None, str | None, str | None]:
    """Return (device, connection_name, mode) for active non-AP Wi-Fi, or (None, None, None)."""
    rc, out = _run(["nmcli", "-t", "-e", "no", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"])
    if rc != 0:
        return None, None, None
    for line in out.splitlines():
        parts = line.split(":", 3)
        if len(parts) == 4 and parts[1] == "wifi" and parts[2] == "connected":
            dev, _, _, conn = parts
            _, mode = _run(["nmcli", "-g", "802-11-wireless.mode", "connection", "show", conn])
            if mode == "ap":
                return None, None, "ap"
            return dev, conn, mode
    return None, None, None


def _has_internet() -> bool:
    for url, status, marker in PROBES:
        try:
            req = urllib.request.Request(url, method="GET")
            with urllib.request.urlopen(req, timeout=3) as r:
                if r.status == status and r.geturl() == url and marker in r.read(256):
                    return True
        except Exception:
            continue
    return False


def _saved_autoconnect_profiles() -> dict[str, str]:
    """Map SSID -> profile name for saved autoconnect Wi-Fi profiles (excluding APs)."""
    rc, out = _run(["nmcli", "-t", "-e", "no", "-f", "NAME,TYPE,AUTOCONNECT", "connection", "show"])
    if rc != 0:
        return {}
    by_ssid: dict[str, str] = {}
    for line in out.splitlines():
        parts = line.rsplit(":", 2)
        if len(parts) != 3:
            continue
        name, typ, auto = parts
        if typ != "802-11-wireless" or auto != "yes":
            continue
        rc2, info = _run(["nmcli", "-e", "no", "-g",
                          "802-11-wireless.ssid,802-11-wireless.mode,802-11-wireless-security.key-mgmt",
                          "connection", "show", name])
        if rc2 != 0:
            continue
        lines = info.splitlines()
        ssid = lines[0].strip() if lines else ""
        mode = lines[1].strip() if len(lines) > 1 else ""
        secured = len(lines) > 2 and lines[2].strip() not in ("", "--")
        # open networks are trivial to impersonate: never auto-switch to one
        if ssid and mode != "ap" and secured:
            by_ssid[ssid] = name
    return by_ssid


def _parse_rate(rate_str: str) -> int:
    try:
        return int(rate_str.split()[0])
    except Exception:
        return 0


def _best_candidate(dev: str, current_conn: str, cooldowns: dict[str, float]) -> tuple[str, str, int] | None:
    saved = _saved_autoconnect_profiles()
    if not saved:
        return None
    _run(["nmcli", "device", "wifi", "rescan", "ifname", dev], timeout=10)
    time.sleep(1.5)
    rc, out = _run(["nmcli", "-t", "-e", "no", "-f", "IN-USE,SIGNAL,RATE,SSID", "device", "wifi", "list", "ifname", dev])
    if rc != 0:
        return None

    now = time.time()
    best = None
    best_score = -1
    for line in out.splitlines():
        parts = line.split(":", 3)          # SSID last: it may contain ":"
        if len(parts) < 4:
            continue
        in_use, sig_s, rate_s, ssid = parts
        if in_use.strip() == "*" or not ssid or ssid not in saved:
            continue
        prof = saved[ssid]
        if prof == current_conn or cooldowns.get(prof, 0) > now:
            continue
        try:
            sig = int(sig_s)
        except ValueError:
            sig = 0
        if sig < 35:
            continue
        rate = _parse_rate(rate_s)
        score = sig * 10 + min(rate, 2400) // 20
        if score > best_score:
            best_score = score
            best = (prof, ssid, sig)
    return best


def _notify(title: str, body: str):
    _run(["notify-send", "-a", "Wi-Fi", "-t", "4000", title, body], timeout=3)


def _acquire_lock():
    RUNTIME_DIR.mkdir(parents=True, exist_ok=True)
    fd = open(LOCK_FILE, "w")
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        sys.exit(0)
    fd.write(str(os.getpid()))
    fd.flush()
    return fd


def main():
    _lock_fd = _acquire_lock()
    fail_counts: dict[str, int] = {}
    cooldowns: dict[str, float] = {}

    while True:
        interval = CHECK_INTERVAL * 3 if SAVER_FLAG.exists() else CHECK_INTERVAL
        dev, conn, _mode = _active_wifi()
        # a concurrent hotspot shares the radio channel: switching would break it
        if not dev or not conn or HOTSPOT_ACTIVE.exists():
            fail_counts.clear()
            time.sleep(interval)
            continue

        if _has_internet():
            fail_counts[conn] = 0
        else:
            fail_counts[conn] = fail_counts.get(conn, 0) + 1
            if fail_counts[conn] >= FAILS_BEFORE_SWITCH:
                cand = _best_candidate(dev, conn, cooldowns)
                if cand:
                    prof, ssid, sig = cand
                    cooldowns[conn] = time.time() + COOLDOWN_SEC
                    rc, _ = _run(["nmcli", "connection", "up", prof, "ifname", dev], timeout=15)
                    if rc == 0:
                        fail_counts[conn] = 0
                        _notify("Switched Wi-Fi", f"Connected to {ssid} ({sig}%) — no internet on {conn}")
                    else:
                        cooldowns[prof] = time.time() + COOLDOWN_SEC
                else:
                    fail_counts[conn] = 0

        time.sleep(interval)


if __name__ == "__main__":
    main()
