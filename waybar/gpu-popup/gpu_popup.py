#!/usr/bin/env python3
"""Dmon GPU & Exam Mode popup opened by the Waybar GPU module.

Provides quick toggles for:
  - NVIDIA discrete GPU runtime power policy (Always awake vs Auto sleep)
  - Dmon Exam Mode (blocks focus-stealing, mutes alerts, pauses auto-lock)

Keys: Esc = close, w/a = GPU Awake, s = GPU Sleep, e = Toggle Exam Mode.
"""
import fcntl
import importlib.util
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.join(os.path.dirname(HERE), "scripts")
sys.path.insert(0, HERE)
sys.path.insert(0, SCRIPTS)
import warm  # noqa: E402

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, GLib, Gtk, GtkLayerShell, Pango

import animations

RUN = warm.RUN
STATE = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
CONFIG = os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config")

LOCK_PATH = f"{RUN}/gpu-popup.lock"
PID_PATH = f"{RUN}/gpu-popup.pid"
CSS_PATH = os.path.join(HERE, "styles.css")
GPU_SCRIPT = os.path.join(SCRIPTS, "gpu-status.py")
EXAM_SCRIPT = os.path.join(CONFIG, "sway", "exam-mode.sh")
EXAM_FLAG = os.path.join(RUN, "dmon-exam")
EXAM_LOG = os.path.join(STATE, "dmon", "exam-focus.log")

BAR_HEIGHT = 34 + 8 + 6
GAP = 10
REFRESH_S = 2

ICON_GPU = "\U000F08AE"    # 󰢮
ICON_AWAKE = "\U000F0425"  # 󰐥
ICON_SLEEP = "\U000F0904"  # 󰤄
ICON_EXAM = "\U000F0516"   # 󰔖


def _load_gpu_module():
    spec = importlib.util.spec_from_file_location("dmon_gpu_status", GPU_SCRIPT)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


gpu_mod = _load_gpu_module()


def _label(text, *classes, xalign=0.0, hexpand=False, wrap=False):
    lbl = Gtk.Label(label=text)
    lbl.set_xalign(xalign)
    if hexpand:
        lbl.set_hexpand(True)
    if wrap:
        lbl.set_line_wrap(True)
        lbl.set_max_width_chars(38)
    else:
        lbl.set_ellipsize(Pango.EllipsizeMode.END)
    for c in classes:
        lbl.get_style_context().add_class(c)
    return lbl


def _run_bg(fn, done):
    """Run fn() off the GTK thread; call done(result, error) on the main loop."""
    def worker():
        try:
            res, err = fn(), None
        except BaseException as exc:
            res, err = None, str(exc) or exc.__class__.__name__
        GLib.idle_add(done, res, err)

    threading.Thread(target=worker, daemon=True).start()


def _poke_waybar():
    try:
        subprocess.Popen(
            ["pkill", "-u", str(os.getuid()), "-RTMIN+11", "-x", "waybar"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError:
        pass


def _exam_env():
    env = os.environ.copy()
    local_bin = os.path.expanduser("~/.local/bin")
    path = env.get("PATH", "")
    if local_bin not in path.split(":"):
        env["PATH"] = f"{local_bin}:{path}" if path else local_bin
    return env


def read_exam_state():
    active = os.path.isfile(EXAM_FLAG)
    tail = ""
    try:
        if os.path.isfile(EXAM_LOG):
            lines = Path(EXAM_LOG).read_text(encoding="utf-8", errors="replace").splitlines()
            tail = "\n".join(lines[-5:])
    except OSError:
        pass
    return {"active": active, "log_tail": tail}


def set_exam_mode(enable):
    if not os.path.isfile(EXAM_SCRIPT):
        raise ValueError(f"Exam mode script not found at {EXAM_SCRIPT}")
    action = "on" if enable else "off"
    res = subprocess.run(
        ["bash", EXAM_SCRIPT, action],
        env=_exam_env(),
        capture_output=True,
        text=True,
        timeout=8,
        check=False,
    )
    if res.returncode != 0:
        raise ValueError((res.stderr or res.stdout or "Failed to toggle exam mode").strip())
    return read_exam_state()


def read_gpu_state():
    gpu = gpu_mod.nvidia_gpu()
    if gpu is None:
        return {
            "present": False,
            "helper": gpu_mod.HELPER.is_file(),
            "state": "missing",
            "policy": "unknown",
            "telemetry": None,
            "audio": "",
            "clients": [],
            "address": "",
        }
    state = gpu_mod.read(gpu / "power/runtime_status") or "unknown"
    policy = gpu_mod.read(gpu / "power/control") or "unknown"
    audio = gpu_mod.read(gpu.with_name(gpu.name.rsplit(".", 1)[0] + ".1") / "power/runtime_status")
    sample = gpu_mod.telemetry(gpu) if (policy == "on" and state == "active") else None
    clients = []
    if policy == "auto" and state == "active":
        for proc in gpu_mod.PROC.glob("[0-9]*"):
            if gpu_mod.gpu_client(proc, gpu):
                clients.append(gpu_mod.read(proc / "comm") or proc.name)
                if len(clients) >= 3:
                    break
    return {
        "present": True,
        "helper": gpu_mod.HELPER.is_file(),
        "state": state,
        "policy": policy,
        "telemetry": sample,
        "audio": audio,
        "clients": clients,
        "address": gpu.name,
    }


def should_apply_gpu_policy(cur_policy, cur_state, target_policy):
    if target_policy == "on":
        return not (cur_policy == "on" and cur_state == "active")
    if target_policy == "auto":
        return not (cur_policy == "auto" and cur_state == "suspended")
    return True


def apply_gpu_policy(target_policy):
    gpu = gpu_mod.nvidia_gpu()
    if gpu is None:
        raise ValueError("NVIDIA GPU with a loaded driver was not detected.")
    gpu_mod.set_policy(gpu, target_policy)
    if target_policy == "auto":
        if gpu_mod.read(gpu / "power/runtime_status") != "suspended":
            gpu_mod.release_idle_image_runtime(gpu)
        gpu_mod.wait_for_runtime(gpu, "suspended", 8.0)
    else:
        gpu_mod.wait_for_runtime(gpu, "active", 5.0)
    return read_gpu_state()


class GpuPopup(Gtk.Window):
    """Layer-shell popup for NVIDIA GPU power policy and Exam Mode."""

    def __init__(self, on_closed):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.on_closed = on_closed
        self._busy_gpu = False
        self._busy_exam = False
        self._syncing_switch = False
        self._refresh_id = None
        self._gpu = None
        self._exam = None

        self.get_style_context().add_class("wifi-popup")
        self.set_decorated(False)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.set_app_paintable(True)

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "wifi-popup")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_exclusive_zone(self, -1)
        for edge in (
            GtkLayerShell.Edge.TOP,
            GtkLayerShell.Edge.RIGHT,
            GtkLayerShell.Edge.BOTTOM,
            GtkLayerShell.Edge.LEFT,
        ):
            GtkLayerShell.set_anchor(self, edge, True)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.ON_DEMAND)

        self.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        self.connect("button-press-event", self._on_outside_click)
        self.connect("key-press-event", self._on_key)
        self.connect("realize", self._load_css)

        self._root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self._root.get_style_context().add_class("wifi-popup-panel")
        self._root.get_style_context().add_class("gpu-panel")
        self._root.set_halign(Gtk.Align.END)
        self._root.set_valign(Gtk.Align.START)
        self._root.set_margin_end(GAP)
        self.add(self._root)

        # ---- Header ----------------------------------------------------------
        head = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        head.get_style_context().add_class("gpu-header")
        head.pack_start(_label("GPU & Exam", "title"), False, False, 0)
        self._head_sub = _label("", "subtitle", xalign=1.0, hexpand=True)
        head.pack_end(self._head_sub, True, True, 0)
        self._root.pack_start(head, False, False, 0)

        sep = Gtk.Box()
        sep.get_style_context().add_class("wifi-separator")
        self._root.pack_start(sep, False, False, 0)

        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        body.get_style_context().add_class("gpu-body")

        # ---- NVIDIA GPU Card -------------------------------------------------
        self._gpu_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self._gpu_card.get_style_context().add_class("gpu-card")

        gpu_top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        gpu_top.pack_start(_label(ICON_GPU, "gpu-card-icon"), False, False, 0)
        gpu_titles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        gpu_titles.pack_start(_label("NVIDIA GPU", "gpu-card-title"), False, False, 0)
        self._gpu_detail = _label("Checking status…", "gpu-card-detail", wrap=True)
        gpu_titles.pack_start(self._gpu_detail, False, False, 0)
        gpu_top.pack_start(gpu_titles, True, True, 0)
        self._gpu_pill = _label("…", "gpu-pill", xalign=0.5)
        self._gpu_pill.set_valign(Gtk.Align.START)
        gpu_top.pack_end(self._gpu_pill, False, False, 0)
        self._gpu_card.pack_start(gpu_top, False, False, 0)

        seg = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
        seg.set_homogeneous(True)
        seg.get_style_context().add_class("gpu-segment")
        self._awake_btn = Gtk.Button(label=f"{ICON_AWAKE}  Awake")
        self._awake_btn.set_can_focus(False)
        self._awake_btn.get_style_context().add_class("gpu-mode-btn")
        self._awake_btn.set_tooltip_text("Keep the NVIDIA GPU awake (policy: on) [A/W]")
        self._awake_btn.connect("clicked", lambda *_: self._set_gpu("on"))

        self._sleep_btn = Gtk.Button(label=f"{ICON_SLEEP}  Sleep")
        self._sleep_btn.set_can_focus(False)
        self._sleep_btn.get_style_context().add_class("gpu-mode-btn")
        self._sleep_btn.set_tooltip_text("Allow automatic runtime sleep (policy: auto) [S]")
        self._sleep_btn.connect("clicked", lambda *_: self._set_gpu("auto"))

        seg.pack_start(self._awake_btn, True, True, 0)
        seg.pack_start(self._sleep_btn, True, True, 0)
        self._gpu_card.pack_start(seg, False, False, 0)

        self._gpu_error = _label("", "gpu-error", wrap=True)
        self._gpu_error.set_no_show_all(True)
        self._gpu_card.pack_start(self._gpu_error, False, False, 0)
        body.pack_start(self._gpu_card, False, False, 0)

        # ---- Exam Mode Card --------------------------------------------------
        self._exam_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self._exam_card.get_style_context().add_class("gpu-card")

        exam_top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        exam_top.pack_start(_label(ICON_EXAM, "gpu-card-icon"), False, False, 0)
        exam_titles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        exam_head_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        exam_head_row.pack_start(_label("Exam Mode", "gpu-card-title"), False, False, 0)
        self._exam_pill = _label("OFF", "gpu-pill", xalign=0.5)
        exam_head_row.pack_start(self._exam_pill, False, False, 0)
        exam_titles.pack_start(exam_head_row, False, False, 0)
        self._exam_detail = _label("Block focus-steal · Mute alerts · Pause auto-lock",
                                   "gpu-card-detail", wrap=True)
        exam_titles.pack_start(self._exam_detail, False, False, 0)
        exam_top.pack_start(exam_titles, True, True, 0)

        self._exam_switch = Gtk.Switch()
        self._exam_switch.set_can_focus(False)
        self._exam_switch.set_valign(Gtk.Align.CENTER)
        self._exam_switch.set_tooltip_text("Toggle Exam Mode [E]")
        self._exam_switch.connect("state-set", self._on_exam_toggled)
        exam_top.pack_end(self._exam_switch, False, False, 0)
        self._exam_card.pack_start(exam_top, False, False, 0)

        self._exam_error = _label("", "gpu-error", wrap=True)
        self._exam_error.set_no_show_all(True)
        self._exam_card.pack_start(self._exam_error, False, False, 0)

        self._log_btn = Gtk.Button(label="Show recent focus log ▾")
        self._log_btn.set_can_focus(False)
        self._log_btn.set_no_show_all(True)
        self._log_btn.set_halign(Gtk.Align.START)
        self._log_btn.get_style_context().add_class("gpu-log-btn")
        self._log_btn.connect("clicked", self._toggle_log)
        self._exam_card.pack_start(self._log_btn, False, False, 0)

        self._log_revealer = Gtk.Revealer()
        self._log_revealer.set_transition_type(Gtk.RevealerTransitionType.SLIDE_DOWN)
        self._log_revealer.set_transition_duration(140)
        self._log_lbl = _label("", "gpu-log-text", wrap=True)
        self._log_lbl.set_max_width_chars(44)
        self._log_revealer.add(self._log_lbl)
        self._exam_card.pack_start(self._log_revealer, False, False, 0)

        body.pack_start(self._exam_card, False, False, 0)
        self._root.pack_start(body, False, False, 0)

        self._refresh_now()
        self._refresh_id = GLib.timeout_add_seconds(REFRESH_S, self._on_poll)

    def _load_css(self, *_):
        provider = Gtk.CssProvider()
        try:
            provider.load_from_path(CSS_PATH)
        except GLib.Error as exc:
            print(f"styles.css failed to load: {exc}", file=sys.stderr)
        Gtk.StyleContext.add_provider_for_screen(
            Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )

    def show_animated(self):
        animations.show_at_button(self, self._root, BAR_HEIGHT, GAP)

    def _on_poll(self):
        if not self._busy_gpu and not self._busy_exam:
            self._refresh_now()
        return GLib.SOURCE_CONTINUE

    def _refresh_now(self):
        _run_bg(lambda: (read_gpu_state(), read_exam_state()), self._apply_snapshot)

    def _apply_snapshot(self, res, err):
        if err or res is None:
            return False
        gpu, exam = res
        prev_gpu = self._gpu
        self._gpu = gpu
        self._exam = exam
        self._render_gpu(gpu)
        self._render_exam(exam)
        self._render_header()
        if prev_gpu and (prev_gpu["state"], prev_gpu["policy"]) != (gpu["state"], gpu["policy"]):
            _poke_waybar()
        return False

    def _render_header(self):
        bits = []
        if self._gpu:
            if not self._gpu["present"]:
                bits.append("no dGPU")
            elif self._gpu["policy"] == "on":
                bits.append(self._gpu["telemetry"] or "awake")
            elif self._gpu["state"] == "suspended":
                bits.append("sleeping")
            else:
                bits.append(self._gpu["state"])
        if self._exam and self._exam["active"]:
            bits.append("exam on")
        self._head_sub.set_text(" · ".join(bits))

    def _render_gpu(self, g):
        ctx = self._gpu_card.get_style_context()
        pctx = self._gpu_pill.get_style_context()
        for cls in ("awake", "sleep", "transition"):
            pctx.remove_class(cls)

        if not g["present"]:
            ctx.remove_class("is-active")
            self._gpu_pill.set_text("N/A")
            self._gpu_detail.set_text("NVIDIA GPU with a loaded driver was not detected.")
            self._awake_btn.set_sensitive(False)
            self._sleep_btn.set_sensitive(False)
            return

        policy = g["policy"]
        state = g["state"]
        awake_on = policy == "on"
        sleep_settled = policy == "auto" and state == "suspended"
        sleep_pending = policy == "auto" and state != "suspended"

        self._awake_btn.set_sensitive(not self._busy_gpu and g["helper"])
        self._sleep_btn.set_sensitive(not self._busy_gpu and g["helper"])
        for btn, selected, pending in (
            (self._awake_btn, awake_on, False),
            (self._sleep_btn, sleep_settled, sleep_pending),
        ):
            bctx = btn.get_style_context()
            (bctx.add_class if selected else bctx.remove_class)("selected")
            (bctx.add_class if pending else bctx.remove_class)("pending")

        if self._busy_gpu:
            self._gpu_pill.set_text("Switching…")
            pctx.add_class("transition")
        elif awake_on:
            ctx.add_class("is-active")
            self._gpu_pill.set_text("Awake" if state == "active" else state.title())
            pctx.add_class("awake")
        elif state == "suspended":
            ctx.remove_class("is-active")
            self._gpu_pill.set_text("Sleeping")
            pctx.add_class("sleep")
        else:
            ctx.remove_class("is-active")
            self._gpu_pill.set_text("Idling" if state == "active" else state.title())
            pctx.add_class("transition")

        lines = []
        if awake_on:
            lines.append(f"Always awake · {g['telemetry'] or state}")
        elif state == "suspended":
            lines.append("Auto sleep · Suspended (0 W)")
        else:
            msg = f"Auto sleep · {state}"
            if g["clients"]:
                msg += f" (open in {', '.join(g['clients'])})"
            lines.append(msg)
        if g["audio"]:
            lines.append(f"HDMI audio {g['audio']}")
        if not g["helper"]:
            lines.append("Helper missing: run nvidia/install-gpu-control.sh")
        self._gpu_detail.set_text(" · ".join(lines))

    def _render_exam(self, ex):
        active = ex["active"]
        ctx = self._exam_card.get_style_context()
        pctx = self._exam_pill.get_style_context()
        (ctx.add_class if active else ctx.remove_class)("is-active")
        (pctx.add_class if active else pctx.remove_class)("exam-on")
        self._exam_pill.set_text("ON" if active else "OFF")
        self._exam_detail.set_text(
            "Focus-steal blocked · Alerts muted · Auto-lock off"
            if active
            else "Block focus-steal · Mute alerts · Pause auto-lock"
        )
        self._syncing_switch = True
        self._exam_switch.set_active(active)
        self._exam_switch.set_state(active)
        self._syncing_switch = False
        self._exam_switch.set_sensitive(not self._busy_exam)

        has_log = bool(ex["log_tail"])
        self._log_btn.set_visible(has_log)
        if has_log:
            self._log_lbl.set_text(ex["log_tail"])
        else:
            self._log_revealer.set_reveal_child(False)

    def _set_gpu(self, target_policy):
        if self._busy_gpu or not self._gpu or not self._gpu["present"]:
            return
        if not should_apply_gpu_policy(self._gpu["policy"], self._gpu["state"], target_policy):
            return
        self._busy_gpu = True
        self._gpu_error.hide()
        if self._gpu:
            self._render_gpu(self._gpu)

        def done(res, err):
            self._busy_gpu = False
            if err:
                self._gpu_error.set_text(err)
                self._gpu_error.show()
            elif res is not None:
                self._gpu = res
            if self._gpu:
                self._render_gpu(self._gpu)
            self._render_header()
            _poke_waybar()
            return False

        _run_bg(lambda: apply_gpu_policy(target_policy), done)

    def _on_exam_toggled(self, _switch, state):
        if self._syncing_switch or self._busy_exam:
            return False
        self._toggle_exam(bool(state))
        return True

    def _toggle_exam(self, target):
        if self._busy_exam:
            return
        self._busy_exam = True
        self._exam_error.hide()
        self._exam_switch.set_sensitive(False)

        def done(res, err):
            self._busy_exam = False
            if err:
                self._exam_error.set_text(err)
                self._exam_error.show()
                if self._exam:
                    self._render_exam(self._exam)
            elif res is not None:
                self._exam = res
                self._render_exam(res)
            self._render_header()
            return False

        _run_bg(lambda: set_exam_mode(target), done)

    def _toggle_log(self, *_):
        shown = not self._log_revealer.get_reveal_child()
        self._log_revealer.set_reveal_child(shown)
        self._log_btn.set_label("Hide recent focus log ▴" if shown else "Show recent focus log ▾")

    def _on_outside_click(self, _w, event):
        target = Gtk.get_event_widget(event)
        if target is None:
            return False
        x, y = target.translate_coordinates(self, event.x, event.y)
        if x is None:
            return False
        a = self._root.get_allocation()
        if not (a.x <= x < a.x + a.width and a.y <= y < a.y + a.height):
            self.close_popup()
        return False

    def _on_key(self, _w, event):
        k = event.keyval
        if k == Gdk.KEY_Escape:
            self.close_popup()
            return True
        lower = Gdk.keyval_to_lower(k)
        if lower in (Gdk.KEY_a, Gdk.KEY_w):
            self._set_gpu("on")
            return True
        if lower == Gdk.KEY_s:
            self._set_gpu("auto")
            return True
        if lower == Gdk.KEY_e:
            cur = self._exam["active"] if self._exam else False
            self._toggle_exam(not cur)
            return True
        return False

    def close_popup(self):
        if self._refresh_id is not None:
            GLib.source_remove(self._refresh_id)
            self._refresh_id = None
        self.destroy()
        self.on_closed()
        return False


def main():
    existing = warm.active_pid(PID_PATH)
    if existing:
        os.kill(existing, signal.SIGUSR1)
        return

    lock_fd = os.open(LOCK_PATH, os.O_CREAT | os.O_RDWR)
    try:
        fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return

    def quit_app():
        try:
            os.remove(PID_PATH)
        except FileNotFoundError:
            pass
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_UN)
            os.close(lock_fd)
        except OSError:
            pass
        warm.finish()

    popup = GpuPopup(quit_app)
    GLib.unix_signal_add(
        GLib.PRIORITY_HIGH,
        signal.SIGUSR1,
        lambda: (popup.close_popup(), GLib.SOURCE_REMOVE)[1],
    )
    warm.present(popup, PID_PATH)
    Gtk.main()


if __name__ == "__main__":
    warm.serve_or_run(main)
