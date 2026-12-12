#!/usr/bin/env python3
"""Dmon effective power-mode daemon (SwayFX).

Watches two D-Bus signals with zero polling (GLib MainLoop + Gio):
  1. net.hadess.PowerProfiles (ActiveProfile):
     - power-saver -> 60 Hz display, SwayFX blur/shadows off, 45% brightness cap
     - balanced / performance -> 144 Hz display, blur/shadows on, restore brightness
  2. org.freedesktop.UPower (OnBattery transitions):
     - unplug -> switches profile to power-saver
     - plug   -> switches profile to balanced
Manual Waybar toggles work on both AC and battery without fighting the user.

Call mode (Dmon): while a camera or screen-share stream is running (PipeWire
Video/Source node in state "running", or a process holding /dev/video*), the
display drops to 60 Hz and blur/shadows/animations are paused so the browser's
video encoder gets the CPU/GPU time; on AC the power profile is raised to
performance for the call and restored afterwards (only if still ours).
"""
import fcntl
import json
import os
import pathlib
import subprocess
import sys

import gi

gi.require_version("Gio", "2.0")
gi.require_version("GLib", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

RUNTIME_DIR = pathlib.Path(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/runtime-{os.getuid()}")
LOCK_FILE = RUNTIME_DIR / "graphite-power-mode.lock"
BRI_FILE = RUNTIME_DIR / "graphite-brightness-before-saver"
# read by the bar scripts and daemons that slow down in power-saver
SAVER_FLAG = RUNTIME_DIR / "graphite-saver"
CALL_FLAG = RUNTIME_DIR / "dmon-call-mode"          # present while call mode is on
CALL_PROFILE = RUNTIME_DIR / "dmon-call-profile"    # profile to restore after the call
CALL_POLL_S = 4
CALL_END_GRACE = 2          # quiet polls before leaving call mode (~8 s)

_applied_mode = None
_last_on_battery = None
_pending_timer = None


def _run(cmd: list[str]) -> str:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=3).stdout.strip()
    except Exception:
        return ""


OSD = pathlib.Path(__file__).resolve().with_name("power-osd.py")
OSD_PROFILES = ("performance", "balanced", "power-saver")
_shown_profile = None


def _show_osd(profile: str):
    """Centre-screen popup, only when the profile really changed."""
    global _shown_profile
    if profile == _shown_profile or profile not in OSD_PROFILES:
        return
    _shown_profile = profile
    if OSD.is_file():
        try:
            subprocess.Popen([sys.executable, str(OSD), profile], stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL, start_new_session=True)
        except OSError:
            pass


def _current_profile() -> str:
    return _run(["powerprofilesctl", "get"]) or "balanced"


def _edp_refresh_hz() -> float:
    raw = _run(["swaymsg", "-t", "get_outputs", "-r"])
    if not raw:
        return 0.0
    try:
        for out in json.loads(raw):
            if out.get("name") == "eDP-1":
                mode = out.get("current_mode") or {}
                return float(mode.get("refresh") or 0) / 1000.0
    except Exception:
        pass
    return 0.0


def _visuals(saver: bool):
    """Flag, refresh rate and effects. Safe to repeat (a sway reload resets them)."""
    light = saver or CALL_FLAG.exists()
    try:
        if saver:
            SAVER_FLAG.touch()
        else:
            SAVER_FLAG.unlink(missing_ok=True)
    except OSError:
        pass
    hz = _edp_refresh_hz()
    if light:
        if hz == 0.0 or hz > 70.0:
            _run(["swaymsg", "-q", "output eDP-1 mode 1920x1080@60.001Hz"])
        _run(["swaymsg", "-q", "blur disable; shadows disable; default_dim_inactive 0"])
        _run(["swaymsg", "-q", "animation_duration_ms 0"])
    else:
        if hz == 0.0 or hz < 100.0:
            _run(["swaymsg", "-q", "output eDP-1 mode 1920x1080@144.003Hz"])
        _run(["swaymsg", "-q", "blur enable; shadows enable; default_dim_inactive 0.10"])
        _run(["swaymsg", "-q", "animation_duration_ms 220"])   # as in swayfx.conf


def _apply_saver():
    global _applied_mode
    if _applied_mode == "power-saver":
        return
    _applied_mode = "power-saver"

    _visuals(True)

    cur = _run(["brightnessctl", "get"])
    mx = _run(["brightnessctl", "max"])
    if cur.isdigit() and mx.isdigit() and int(mx) > 0:
        pct = int(cur) * 100 // int(mx)
        if pct > 45:
            try:
                BRI_FILE.write_text(cur)
            except OSError:
                pass
            _run(["brightnessctl", "-q", "set", "45%"])


def _apply_normal(profile: str):
    global _applied_mode
    if _applied_mode == profile:
        return
    _applied_mode = profile

    _visuals(False)

    if BRI_FILE.is_file():
        saved = BRI_FILE.read_text().strip()
        if saved.isdigit():
            _run(["brightnessctl", "-q", "set", saved])
        try:
            BRI_FILE.unlink()
        except OSError:
            pass


def _video_streams_active() -> bool:
    """True while a camera or screen-cast stream is running (no user-visible cost)."""
    raw = _run(["pw-dump"])
    if raw:
        try:
            for obj in json.loads(raw):
                info = obj.get("info") or {}
                props = info.get("props") or {}
                if str(props.get("media.class", "")).startswith("Video/Source") and info.get("state") == "running":
                    return True
        except ValueError:
            pass
    me = os.getuid()
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            if os.stat(f"/proc/{pid}").st_uid != me:
                continue
            for fd in os.listdir(f"/proc/{pid}/fd"):
                try:
                    if os.readlink(f"/proc/{pid}/fd/{fd}").startswith("/dev/video"):
                        return True
                except OSError:
                    continue
        except OSError:
            continue
    return False


def _notify(body: str):
    _run(["notify-send", "-a", "Dmon", "-t", "3500", "-i", "camera-video-symbolic", "Call mode", body])


def _call_enter(on_battery: bool):
    CALL_FLAG.touch()
    prof = _current_profile()
    if not on_battery and prof == "balanced":
        CALL_PROFILE.write_text(prof)
        _run(["powerprofilesctl", "set", "performance"])
    _visuals(prof == "power-saver")
    _notify("Effects paused and display at 60 Hz for a smoother call.")


def _call_leave():
    CALL_FLAG.unlink(missing_ok=True)
    if CALL_PROFILE.is_file():
        saved = CALL_PROFILE.read_text().strip() or "balanced"
        CALL_PROFILE.unlink(missing_ok=True)
        if _current_profile() == "performance":      # the user did not change it meanwhile
            _run(["powerprofilesctl", "set", saved])
    _visuals(_current_profile() == "power-saver")


def apply_for_profile(profile: str | None = None):
    prof = profile or _current_profile()
    if prof == "power-saver":
        _apply_saver()
    else:
        _apply_normal(prof)
    return False


def _schedule_apply(profile: str | None = None):
    global _pending_timer
    if _pending_timer is not None:
        GLib.source_remove(_pending_timer)
    _pending_timer = GLib.timeout_add(150, lambda: (_clear_timer(), apply_for_profile(profile))[1])


def _clear_timer():
    global _pending_timer
    _pending_timer = None


def _acquire_lock():
    RUNTIME_DIR.mkdir(parents=True, exist_ok=True)
    fd = open(LOCK_FILE, "a+")                # "w" would wipe the running daemon's PID
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        sys.exit(0)
    fd.truncate(0)
    fd.write(str(os.getpid()))
    fd.flush()
    return fd


def main():
    global _last_on_battery

    if len(sys.argv) > 1 and sys.argv[1] in ("power-saver", "balanced", "performance"):
        _run(["powerprofilesctl", "set", sys.argv[1]])
        apply_for_profile(sys.argv[1])
        return

    if "--reapply" in sys.argv:  # after a sway reload; brightness is left alone
        _visuals(_current_profile() == "power-saver")
        return

    _lock_fd = _acquire_lock()  # keep fd open for process lifetime

    sys_bus = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)

    pp_proxy = Gio.DBusProxy.new_sync(
        sys_bus,
        Gio.DBusProxyFlags.NONE,
        None,
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
        None,
    )

    up_proxy = Gio.DBusProxy.new_sync(
        sys_bus,
        Gio.DBusProxyFlags.NONE,
        None,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower",
        "org.freedesktop.UPower",
        None,
    )

    on_bat_var = up_proxy.get_cached_property("OnBattery")
    _last_on_battery = bool(on_bat_var.unpack()) if on_bat_var else False

    # Sync initial state with current AC/battery or active profile
    if _last_on_battery and _current_profile() != "power-saver":
        _run(["powerprofilesctl", "set", "power-saver"])
    apply_for_profile()
    global _shown_profile
    _shown_profile = _current_profile()      # no popup just for logging in

    def on_pp_changed(_proxy, changed, _invalidated):
        d = changed.unpack()
        if "ActiveProfile" in d:
            _show_osd(str(d["ActiveProfile"]))
            _schedule_apply(str(d["ActiveProfile"]))

    def on_up_changed(_proxy, changed, _invalidated):
        global _last_on_battery
        d = changed.unpack()
        if "OnBattery" not in d:
            return
        on_bat = bool(d["OnBattery"])
        if on_bat == _last_on_battery:
            return
        _last_on_battery = on_bat
        target = "power-saver" if on_bat else "balanced"
        _run(["powerprofilesctl", "set", target])
        _schedule_apply(target)

    # a crash or restart must not leave call mode stuck on
    if CALL_FLAG.exists():
        _call_leave()
    quiet = {"n": 0}

    def poll_call():
        active = _video_streams_active()
        if active:
            quiet["n"] = 0
            if not CALL_FLAG.exists():
                _call_enter(bool(_last_on_battery))
        elif CALL_FLAG.exists():
            quiet["n"] += 1
            if quiet["n"] >= CALL_END_GRACE:
                quiet["n"] = 0
                _call_leave()
        return True

    if os.environ.get("DMON_CALL_MODE", "1") != "0":
        GLib.timeout_add_seconds(CALL_POLL_S, poll_call)

    pp_proxy.connect("g-properties-changed", on_pp_changed)
    up_proxy.connect("g-properties-changed", on_up_changed)

    GLib.MainLoop().run()


if __name__ == "__main__":
    main()
