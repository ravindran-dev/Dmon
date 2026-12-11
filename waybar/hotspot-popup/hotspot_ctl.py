"""Hotspot start/stop + client controls that keep this laptop online.

Use a virtual interface alongside the Wi-Fi connection when possible. Intel
iwlwifi can run a standard AP on a shared channel, or a Wi-Fi Direct group
owner on a second channel on adapters that advertise that combination. If
neither can work, callers must ask before taking over a connected interface.
Root work goes through pkexec: starting an AP asks for a password; stopping
and client controls don't.
"""
import json
import os
import re
import subprocess
import time
from pathlib import Path

HELPER = "/usr/local/bin/graphite-hotspot-helper"      # no password
AP_HELPER = "/usr/local/bin/graphite-hotspot-ap"       # asks for one
P2P_HOSTAPD = "/usr/local/libexec/graphite-hostapd-p2p"
RUN_DIR = Path("/run/graphite-hotspot")
BAD_CHANNELS = Path.home() / ".local/share/waybar-hotspot/no-concurrent-channels.json"
POLICY = "/usr/share/polkit-1/actions/org.graphite.hotspot.policy"
PARENT = "wlo1"
VIF = "ap0"
PAUSED_FILE = Path.home() / ".local/share/waybar-hotspot/paused.json"
# the Wi-Fi connection the hotspot displaced (single-interface mode), so stop
# can bring exactly that one back
RESUME_FILE = Path(f"/run/user/{os.getuid()}/hotspot-resume-connection")


def run(*cmd, check=True, timeout=30, input=None):
    p = subprocess.run(cmd, text=True, capture_output=True, timeout=timeout, input=input)
    if check and p.returncode:
        raise RuntimeError((p.stderr or p.stdout).strip() or f"{cmd[0]} failed")
    return p.stdout.strip()


def set_psk(profile, psk):
    """Store a new passphrase without putting it in a process argument list."""
    import gi
    gi.require_version("NM", "1.0")
    from gi.repository import NM
    client = NM.Client.new(None)       # must outlive conn, or the object is dropped
    conn = client.get_connection_by_id(profile)
    security = conn and conn.get_setting_wireless_security()
    if not security:
        raise RuntimeError(f"No secured connection named {profile}")
    security.set_property(NM.SETTING_WIRELESS_SECURITY_PSK, psk)
    if not conn.verify():
        raise RuntimeError("NetworkManager rejected the passphrase")
    conn.commit_changes(True, None)


def helper_ready():
    return os.access(HELPER, os.X_OK) and os.access(AP_HELPER, os.X_OK) and os.path.exists(POLICY)


def helper(*args):
    if not helper_ready():
        raise RuntimeError("Hotspot helper not installed (run: sudo ~/swayfx/install-root.sh)")
    return run("pkexec", HELPER, *args)


def start_ap(psk, *args):
    if not helper_ready():
        raise RuntimeError("Hotspot helper not installed (run: sudo ~/swayfx/install-root.sh)")
    # long timeout: the user may be typing their password
    return run("pkexec", AP_HELPER, "ap-start", *args, input=psk + "\n", timeout=120)


def iface_exists(name):
    return os.path.exists(f"/sys/class/net/{name}")


def client_link():
    """{'ssid','freq','channel'} of the laptop's own Wi-Fi connection, or None."""
    out = run("iw", "dev", PARENT, "link", check=False)
    if not out or out.startswith("Not connected"):
        return None
    ssid = re.search(r"SSID: (.+)", out)
    freq = re.search(r"freq: (\d+)", out)
    if not freq:
        return None
    f = int(freq.group(1))
    ch = (f - 2407) // 5 if f < 3000 else (f - 5000) // 5
    return {"ssid": ssid.group(1) if ssid else "", "freq": f, "channel": ch}


def _ir_concurrent(freq):
    """Does the chip's own regulatory domain mark `freq` IR-CONCURRENT
    (transmitting allowed while a client link shares the channel)?"""
    out = run("iw", "reg", "get", check=False)
    phy = out.split("(self-managed)", 1)[-1] if "(self-managed)" in out else out
    for lo, hi, flags in re.findall(r"\((\d+) - (\d+) @[^)]*\)[^\n]*?((?:, [A-Z0-9-]+)*)\n", phy):
        if int(lo) + 10 <= freq <= int(hi) - 10 and "IR-CONCURRENT" in flags:
            return True
    return False


def _known_bad():
    try:
        return set(json.loads(BAD_CHANNELS.read_text()))
    except (OSError, ValueError):
        return set()


def _mark_bad(freq):
    BAD_CHANNELS.parent.mkdir(parents=True, exist_ok=True)
    BAD_CHANNELS.write_text(json.dumps(sorted(_known_bad() | {freq})))


def ap_allowed(freq, concurrent=False):
    """May this chip start an AP on `freq`? Plain channels: no 'No IR' /
    disabled / radar. With a client link on the same channel (`concurrent`),
    'No IR' is lifted where the regdomain says IR-CONCURRENT - unless the
    kernel already refused it once on this machine."""
    out = run("iw", "phy", "phy0", "channels", check=False)
    block = re.search(rf"\* {freq} MHz.*?(?=\n\s*\* \d+ MHz|\Z)", out, re.S)
    if not block:
        return False
    text = block.group(0)
    if any(flag in text for flag in ("Disabled", "Radar detection")):
        return False
    if "No IR" not in text:
        return True
    return concurrent and _ir_concurrent(freq) and freq not in _known_bad()


def hostapd_ready():
    return any(os.access(os.path.join(d, "hostapd"), os.X_OK) for d in ("/usr/bin", "/usr/sbin"))


def p2p_channel():
    """Pick a 2.4 GHz channel if the radio supports concurrent STA + P2P-GO."""
    if not os.access(P2P_HOSTAPD, os.X_OK):
        return None
    details = run("iw", "phy", "phy0", "info", check=False)
    combos = details.partition("valid interface combinations:")[2]
    candidates = re.findall(r"^\s*\*\s*(#\{[^*]+?#channels\s*<=\s*\d+)", combos, re.M)
    if not any("managed" in combo and "P2P-GO" in combo
               and int(combo.rsplit("<=", 1)[1]) >= 2 for combo in candidates):
        return None
    return next((channel for channel in (6, 1, 11) if ap_allowed(2407 + 5 * channel)), None)


def concurrent_active():
    return (RUN_DIR / "active").exists()


def profile_active(profile):
    try:
        active = run("nmcli", "-t", "-e", "no", "-f", "NAME", "connection", "show", "--active",
                     timeout=5, check=False)
        return profile in active.splitlines()
    except (OSError, subprocess.TimeoutExpired):
        return False


def is_active(hs):
    return concurrent_active() or profile_active(hs.PROFILE)


class HotspotMonitor:
    """Watch the concurrent helper's files and NetworkManager's connections."""

    def __init__(self, changed, *, leases=False):
        from gi.repository import Gio

        self.changed = changed
        self.names = {"active", "leases"} if leases else {"active"}
        self._directory = Gio.File.new_for_path(str(RUN_DIR))
        self._flags = Gio.FileMonitorFlags.WATCH_MOVES
        self._monitor = None
        # The helper creates its runtime directory on the first start after boot.
        self._parent = self._directory.get_parent().monitor_directory(self._flags, None)
        self._parent.connect("changed", self._directory_changed)
        self._monitor_directory()

        self._bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
        self._subscription = self._bus.signal_subscribe(
            "org.freedesktop.NetworkManager", "org.freedesktop.DBus.Properties", "PropertiesChanged",
            None, None, Gio.DBusSignalFlags.NONE, self._network_changed,
        )
        self._settings_subscription = self._bus.signal_subscribe(
            "org.freedesktop.NetworkManager", "org.freedesktop.NetworkManager.Settings.Connection", None,
            None, None, Gio.DBusSignalFlags.NONE, self._settings_changed,
        )

    def _monitor_directory(self):
        if self._monitor is not None:
            self._monitor.cancel()
            self._monitor = None
        if RUN_DIR.is_dir():
            self._monitor = self._directory.monitor_directory(self._flags, None)
            self._monitor.connect("changed", self._files_changed)

    def _directory_changed(self, _monitor, file, other, _event):
        if file.equal(self._directory) or (other is not None and other.equal(self._directory)):
            self._monitor_directory()
            self.changed()

    def _files_changed(self, _monitor, file, other, _event):
        if file.get_basename() in self.names or (other is not None and other.get_basename() in self.names):
            self.changed()

    def _network_changed(self, _bus, _sender, _path, _interface, _signal, params):
        interface, properties, invalidated = params.unpack()
        keys = properties.keys() | set(invalidated)
        if ((interface == "org.freedesktop.NetworkManager" and "ActiveConnections" in keys)
                or (interface == "org.freedesktop.NetworkManager.Connection.Active" and keys & {"State", "Id"})
                or (interface == "org.freedesktop.NetworkManager.Device.Wireless" and "ActiveAccessPoint" in keys)):
            self.changed()

    def _settings_changed(self, _bus, _sender, _path, _interface, signal, _params):
        if signal in {"Updated", "Removed"}:
            self.changed()

    def close(self):
        self._bus.signal_unsubscribe(self._subscription)
        self._bus.signal_unsubscribe(self._settings_subscription)
        self._parent.cancel()
        if self._monitor is not None:
            self._monitor.cancel()


def alt_network(link):
    """A SAVED Wi-Fi network in range whose channel CAN host a hotspot next to
    it (2.4 GHz, or 5 GHz without No-IR) - e.g. the same router's 2.4 GHz SSID
    when its 5 GHz channel is locked to a No-IR one. Best signal wins."""
    saved = {}
    for line in run("nmcli", "-t", "-f", "NAME,TYPE", "connection", "show", check=False).splitlines():
        name, _, typ = line.rpartition(":")
        if typ == "802-11-wireless" and name and name != "Waybar-Hotspot":
            ssid = run("nmcli", "-g", "802-11-wireless.ssid,802-11-wireless.mode",
                       "connection", "show", name, check=False).splitlines()
            if len(ssid) >= 2 and ssid[1] in ("", "infrastructure"):
                saved[ssid[0]] = name
    best = None
    for line in run("nmcli", "-t", "-f", "SSID,FREQ,SIGNAL", "device", "wifi", "list",
                    "--rescan", "auto", check=False).splitlines():
        parts = line.replace("\\:", "\0").split(":")
        if len(parts) < 3:
            continue
        ssid = parts[0].replace("\0", ":")
        try:
            freq = int(parts[1].split()[0])
            signal = int(parts[2])
        except ValueError:
            continue
        if ssid in saved and ssid != (link or {}).get("ssid") and ap_allowed(freq) \
                and (best is None or signal > best["signal"]):
            best = {"conn": saved[ssid], "ssid": ssid, "freq": freq, "signal": signal}
    return best


def plan():
    """What starting the hotspot would do right now."""
    link = client_link()
    if not link:
        return {"mode": "single", "disconnects": False, "link": None, "reason": ""}
    ready = helper_ready()
    standard_ap = ready and hostapd_ready()
    if standard_ap and ap_allowed(link["freq"], concurrent=True):
        return {"mode": "concurrent", "disconnects": False, "link": link,
                "channel": link["channel"], "p2p": False, "reason": ""}
    if ready and (channel := p2p_channel()) is not None:
        return {"mode": "concurrent", "disconnects": False, "link": link,
                "channel": channel, "p2p": True, "reason": ""}
    reason = (f"{link['ssid']} is on channel {link['channel']}, where this Wi-Fi adapter "
              "cannot start a hotspot alongside the current connection." if standard_ap else
              "Install hostapd and the hotspot helper to keep Wi-Fi connected while sharing.")
    return {"mode": "single", "disconnects": True, "link": link, "reason": reason,
            "alt": alt_network(link) if standard_ap else None}


def _nm(*args, check=True):
    return run("nmcli", "--wait", "20", *args, check=check)


def start(hs, allow_disconnect=False, via_alt=False):
    """Start the hotspot. Returns the plan used. hs = hotspot.py module.
    via_alt: first move the laptop to plan()["alt"] (a saved network on a
    shareable channel), share next to it, and go back on stop()."""
    if via_alt:
        p0 = plan()
        alt, link = p0.get("alt"), p0.get("link")
        if not alt:
            raise RuntimeError("No saved network on a shareable channel is in range.")
        if link:
            RESUME_FILE.write_text(_nm("-g", "GENERAL.CONNECTION", "device", "show", PARENT,
                                       check=False).strip() or link["ssid"])
        _nm("connection", "up", "id", alt["conn"])
        for _ in range(40):                       # wait for the new link to settle
            if (client_link() or {}).get("ssid") == alt["ssid"]:
                break
            time.sleep(0.25)
    p = plan()
    if p["disconnects"] and not allow_disconnect:
        raise PermissionError(p["reason"])
    hs.ensure()
    if p["mode"] == "concurrent":
        link = p["link"]
        ssid = _nm("-g", "802-11-wireless.ssid", "connection", "show", hs.PROFILE)
        psk = _nm("--show-secrets", "-g", "802-11-wireless-security.psk", "connection", "show", hs.PROFILE)
        mode = "p2p" if p["p2p"] else "ap"
        try:
            start_ap(psk, VIF, PARENT, str(p["channel"]), ssid.encode().hex(), mode)
        except RuntimeError as e:
            if not p["p2p"] and re.search(r"no.ir|not allowed for ap", str(e), re.I):
                _mark_bad(link["freq"])
            raise
        for mac in paused():
            try:
                helper("block", mac)
            except RuntimeError:
                pass
        return p
    else:
        # remember which client connection wlo1 is on before the AP takes it
        current = _nm("-g", "GENERAL.CONNECTION", "device", "show", PARENT, check=False).strip()
        if (current and current not in ("--", hs.PROFILE)) or client_link():
            if not allow_disconnect:
                raise PermissionError("Wi-Fi is connected. Starting the hotspot would take over the adapter.")
        if current and current not in ("--", hs.PROFILE):
            RESUME_FILE.write_text(current)
        _nm("connection", "modify", hs.PROFILE,
            "connection.interface-name", PARENT,
            "802-11-wireless.band", "bg", "802-11-wireless.channel", "6")
    _nm("connection", "up", hs.PROFILE)
    for mac in paused():   # re-apply pauses (nft state doesn't survive reboot)
        try:
            helper("block", mac)
        except RuntimeError:
            pass
    return p


def stop(hs):
    if concurrent_active():
        helper("ap-stop")
        try:
            resume = RESUME_FILE.read_text().strip()
        except OSError:
            resume = ""
        RESUME_FILE.unlink(missing_ok=True)
        current = (client_link() or {}).get("ssid")
        if resume and resume != current:
            # we moved to the 2.4 GHz network to share - go back (background)
            subprocess.Popen(["nmcli", "connection", "up", "id", resume],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True)
            return resume
        return ""
    return _stop_single(hs)


def _stop_single(hs):
    """Stop sharing and bring the laptop's own Wi-Fi back.

    NOT `nmcli device connect wlo1`: that re-activates the device's LAST-USED
    connection - the hotspot itself - so stopping restarted it (seen in the
    NetworkManager log: down at 16:01:07.00, hotspot up again 80 ms later)."""
    _nm("connection", "down", hs.PROFILE, check=False)
    if iface_exists(VIF) and helper_ready():
        helper("vif-del", VIF)
    resume = ""
    if not client_link():
        try:
            resume = RESUME_FILE.read_text().strip()
        except OSError:
            resume = ""
        if resume:
            # background: the switch returns now, Wi-Fi reassociates in a few s
            subprocess.Popen(["nmcli", "connection", "up", "id", resume],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True)
        # otherwise NetworkManager autoconnects the best saved network itself
    RESUME_FILE.unlink(missing_ok=True)
    return resume if not client_link() else ""


def ap_iface(hs):
    return VIF if iface_exists(VIF) else hs.hotspot_interface()


# ---- per-client controls -------------------------------------------------
def paused():
    try:
        return set(json.loads(PAUSED_FILE.read_text()))
    except (OSError, ValueError):
        return set()


def _save_paused(macs):
    PAUSED_FILE.parent.mkdir(parents=True, exist_ok=True)
    PAUSED_FILE.write_text(json.dumps(sorted(macs), indent=2) + "\n")


def pause(mac):
    helper("block", mac)
    _save_paused(paused() | {mac})


def resume(mac):
    helper("unblock", mac)
    _save_paused(paused() - {mac})


def kick(hs, mac):
    helper("kick", ap_iface(hs), mac)
