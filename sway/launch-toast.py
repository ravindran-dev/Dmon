#!/usr/bin/env python3
"""Dmon Launch: a bottom-right "app is opening" toast.

Slides in from the right, shows the app with an animated left bar, a spinner and
a sweeping progress line (all in the active Dmon theme), then turns into a tick
and slides away as soon as the app's window appears.

    launch-toast.py NAME [--icon ICON] [--match id1,id2] [--pid PID] [--sub TEXT] [--done TEXT] [--delay SECONDS] [--timeout SECONDS]
"""
import argparse
import json
import math
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, Gio, GLib, Gtk, GtkLayerShell  # noqa: E402

_lib_candidates = [
    os.path.join(os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share")), "dmon", "lib"),
    os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "core", "lib")),
]
for _p in _lib_candidates:
    if os.path.isdir(_p) and _p not in sys.path:
        sys.path.insert(0, _p)
try:
    from dmon_theme import gtk_import as _gtk_import, theme_dir
except ImportError:
    def _gtk_import():
        return ""

    def theme_dir():
        return None

W, H = 336, 84
EDGE = 20          # gap to the screen edge
GAP = 10           # gap between stacked toasts
CSS = _gtk_import() + """
window, .launch-root { background-color: transparent; }
.launch-card {
  background-color: alpha(@bg1, 0.96);
  border: 1px solid alpha(@border, 0.9);
  border-radius: 12px;
}
.launch-icon { background-color: @bg0; border: 1px solid @border; border-radius: 10px; padding: 5px; }
.launch-title { color: @fg; font-family: "JetBrainsMono Nerd Font", monospace; font-size: 13px; font-weight: 700; }
.launch-sub { color: @fg2; font-family: "JetBrainsMono Nerd Font", monospace; font-size: 11px; }
"""


def ease_out(t):
    return 1 - (1 - t) ** 3


def ease_in(t):
    return t ** 3


def rgba(widget, name, fallback):
    ok, c = widget.get_style_context().lookup_color(name)
    return (c.red, c.green, c.blue) if ok else fallback


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _is_descendant(pid, ancestor_pid):
    """True if pid equals or descends from ancestor_pid according to /proc."""
    if not pid or not ancestor_pid or pid <= 1 or ancestor_pid <= 1:
        return False
    seen = set()
    cur = int(pid)
    target = int(ancestor_pid)
    while cur > 1 and cur not in seen:
        if cur == target:
            return True
        seen.add(cur)
        try:
            stat = open(f"/proc/{cur}/stat").read()
            cur = int(stat[stat.rindex(")") + 2:].split()[1])
        except (OSError, ValueError, IndexError):
            return False
    return False


def _tree_windows():
    """Return list of (id, node) for open Sway app containers."""
    try:
        out = subprocess.check_output(["swaymsg", "-t", "get_tree"], stderr=subprocess.DEVNULL, text=True, timeout=0.3)
        tree = json.loads(out)
    except (OSError, subprocess.SubprocessError, ValueError):
        return []
    wins = []
    stack = [tree]
    while stack:
        node = stack.pop()
        if node.get("type") in ("con", "floating_con") and node.get("id") is not None:
            wins.append((node.get("id"), node))
        stack.extend(node.get("nodes") or ())
        stack.extend(node.get("floating_nodes") or ())
    return wins


def _focused_window_id():
    """Return the currently focused Sway container id, or None."""
    for wid, node in _tree_windows():
        if node.get("focused"):
            return wid
    return None


def matches_window(tokens, ev, initial_focus_id=None, target_pid=0):
    """True when a Sway window event indicates the launched app has appeared."""
    change = ev.get("change")
    c = ev.get("container") or {}
    if target_pid and change in ("new", "focus", "title") and _is_descendant(c.get("pid"), target_pid):
        return True
    if not tokens:
        return change == "new"
    if change not in ("new", "focus", "title"):
        return False
    if change == "focus" and initial_focus_id is not None and c.get("id") == initial_focus_id:
        return False
    wp = c.get("window_properties") or {}
    ident = " ".join(filter(None, [
        (c.get("app_id") or "").lower(),
        (wp.get("class") or "").lower(),
        (wp.get("instance") or "").lower(),
        (c.get("name") or "").lower(),
    ]))
    return any(t in ident for t in tokens)


class Toast(Gtk.Window):
    def __init__(self, args):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.args = args
        self.tokens = [t.strip().lower() for t in args.match.split(",") if len(t.strip()) >= 3]
        self.t0 = time.monotonic()
        self.state = "loading"          # loading -> ready -> leaving
        self.ready_at = 0.0
        self.leave_at = None
        self.fraction = None
        self.progress_text = args.sub
        self.result_tone = args.tone
        self.slot = self.claim_slot()

        self.set_app_paintable(True)
        screen = self.get_screen()
        if screen.get_rgba_visual():
            self.set_visual(screen.get_rgba_visual())
        self.css_provider = Gtk.CssProvider()
        self.css_provider.load_from_data(CSS.encode())
        Gtk.StyleContext.add_provider_for_screen(screen, self.css_provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.get_style_context().add_class("launch-root")

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "dmon-launch")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.NONE)
        GtkLayerShell.set_exclusive_zone(self, -1)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.BOTTOM, True)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.RIGHT, True)
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.BOTTOM, EDGE + self.slot * (H + GAP))
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.RIGHT, EDGE)

        card = Gtk.Box()
        card.get_style_context().add_class("launch-card")
        card.set_size_request(W, H)
        self.add(card)

        self.bar = Gtk.DrawingArea()
        self.bar.set_size_request(6, H)
        self.bar.connect("draw", self.draw_bar)
        card.pack_start(self.bar, False, False, 0)

        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        body.set_border_width(12)
        card.pack_start(body, True, True, 0)

        row = Gtk.Box(spacing=12)
        body.pack_start(row, True, True, 0)
        icon = self.load_icon(args.icon)
        icon.get_style_context().add_class("launch-icon")
        row.pack_start(icon, False, False, 0)
        col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, valign=Gtk.Align.CENTER)
        self.title = Gtk.Label(label=args.name, xalign=0)
        self.title.set_ellipsize(3)
        self.title.set_max_width_chars(20)
        self.title.get_style_context().add_class("launch-title")
        self.sub = Gtk.Label(label=args.sub, xalign=0)
        self.sub.set_ellipsize(3)
        self.sub.set_max_width_chars(27)
        self.sub.get_style_context().add_class("launch-sub")
        col.pack_start(self.title, False, False, 0)
        col.pack_start(self.sub, False, False, 0)
        row.pack_start(col, True, True, 0)
        self.spin = Gtk.DrawingArea()
        self.spin.set_size_request(28, 28)
        self.spin.set_valign(Gtk.Align.CENTER)
        self.spin.connect("draw", self.draw_spin)
        row.pack_end(self.spin, False, False, 0)

        self.prog = Gtk.DrawingArea()
        self.prog.set_size_request(-1, 4)
        self.prog.set_margin_top(8)
        self.prog.connect("draw", self.draw_prog)
        body.pack_start(self.prog, False, False, 0)

        self.initial_focus_id = args.before_focus
        if self.initial_focus_id is None and not args.progress_stdin and (self.tokens or not args.pid):
            self.initial_focus_id = _focused_window_id()
        self.before_ids = (
            {int(x) for x in args.before_ids.split(",") if x.strip().isdigit()}
            if args.before_ids is not None else None
        )
        self._fallback_timer = 0
        self.shown = False
        self.watch_pid_only = bool(args.pid and not self.tokens)
        if args.progress_stdin:
            from gi.repository import GioUnix

            self.progress_stream = Gio.DataInputStream.new(GioUnix.InputStream.new(0, False))
            self.progress_stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_progress)
            if (directory := theme_dir()) is not None and directory.is_dir():
                theme = Gio.File.new_for_path(str(directory / "colors.css"))
                self.theme_monitor = theme.monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, None)
                self.theme_monitor.connect("changed", self.reload_colors)
        elif args.instant:
            GLib.timeout_add(220, lambda: (self.finish(), False)[1])
        else:
            if args.pid > 0:
                GLib.timeout_add(80, self.poll_pid)
            if not self.watch_pid_only:
                self.watch_windows()
                if self.before_ids is not None or args.single_instance_id:
                    GLib.idle_add(self.check_windows_once)
                    GLib.timeout_add(300, self.check_windows)
        if not args.progress_stdin:
            GLib.timeout_add(int(args.timeout * 1000), self.timed_out)
        if args.delay > 0:
            GLib.timeout_add(int(args.delay * 1000), self.reveal_toast)
        else:
            self.reveal_toast()

    def reveal_toast(self):
        if self.state != "loading" or self.shown:
            return False
        self.shown = True
        self.t0 = time.monotonic()
        Gtk.Widget.set_opacity(self, 0.0)
        self.show_all()
        GLib.timeout_add(33 if self.args.progress_stdin else 16, self.tick)
        return False

    def reload_colors(self, *_):
        try:
            self.css_provider.load_from_data(CSS.encode())
        except GLib.Error:
            pass

    # ---- stacking: each live toast takes the lowest free slot ----
    def claim_slot(self):
        d = os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "dmon-launch")
        os.makedirs(d, exist_ok=True)
        self.slot_dir = d
        for i in range(6):
            f = os.path.join(d, str(i))
            try:
                pid = int(open(f).read())
                if alive(pid) and pid != os.getpid():
                    continue
            except (OSError, ValueError):
                pass
            open(f, "w").write(str(os.getpid()))
            self.slot_file = f
            return i
        self.slot_file = None
        return 0

    def load_icon(self, name):
        img = Gtk.Image()
        try:
            if name and os.path.isabs(name) and os.path.exists(name):
                from gi.repository import GdkPixbuf
                img.set_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_size(name, 36, 36))
            else:
                theme = Gtk.IconTheme.get_default()
                if name and theme.has_icon(name):
                    img.set_from_icon_name(name, Gtk.IconSize.DND)
                elif name and not name.endswith("-symbolic") and theme.has_icon(name + "-symbolic"):
                    img.set_from_icon_name(name + "-symbolic", Gtk.IconSize.DND)
                elif name:
                    gicon = Gio.Icon.new_for_string(name)
                    img.set_from_gicon(gicon, Gtk.IconSize.DND)
                else:
                    img.set_from_icon_name("application-x-executable", Gtk.IconSize.DND)
                img.set_pixel_size(36)
        except Exception:
            img.set_from_icon_name("application-x-executable", Gtk.IconSize.DND)
            img.set_pixel_size(36)
        return img

    # ---- window events ----
    def watch_windows(self):
        try:
            self.proc = Gio.Subprocess.new(
                ["swaymsg", "-t", "subscribe", "-m", '["window"]'],
                Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE)
            self.stream = Gio.DataInputStream.new(self.proc.get_stdout_pipe())
            self.stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_line)
        except GLib.Error:
            self.proc = None

    def _schedule_new_fallback(self):
        if self.state != "loading" or self._fallback_timer:
            return

        def fire():
            self._fallback_timer = 0
            if self.state == "loading":
                self.finish()
            return False

        self._fallback_timer = GLib.timeout_add(600, fire)

    def check_windows_once(self):
        self.check_windows()
        return False

    def check_windows(self):
        if self.state != "loading":
            return False
        for wid, node in _tree_windows():
            if self.args.single_instance_id and node.get("app_id") == self.args.single_instance_id:
                self.finish()
                return False
            is_new = self.before_ids is not None and wid not in self.before_ids
            change = "new" if is_new else "focus" if node.get("focused") else None
            if change and matches_window(self.tokens, {"change": change, "container": node},
                                         self.initial_focus_id, self.args.pid):
                self.finish()
                return False
            if is_new:
                self._schedule_new_fallback()
        return True

    def on_line(self, stream, res):
        try:
            line, _ = stream.read_line_finish_utf8(res)
        except GLib.Error:
            return
        if line is None:
            return
        try:
            ev = json.loads(line)
            if matches_window(self.tokens, ev, self.initial_focus_id, self.args.pid):
                self.finish()
            elif (
                ev.get("change") == "new"
                and self.before_ids is not None
                and (ev.get("container") or {}).get("id") not in self.before_ids
            ):
                self._schedule_new_fallback()
        except (ValueError, AttributeError):
            pass
        if self.state == "loading":
            stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_line)

    def on_progress(self, stream, result):
        try:
            line, _ = stream.read_line_finish_utf8(result)
        except GLib.Error:
            line = None
        if line is None:
            self.timed_out()
            return
        try:
            event = json.loads(line)
        except ValueError:
            event = None
        if isinstance(event, dict):
            outcome = event.get("result")
            message = event.get("message")
            if outcome in ("complete", "failed", "cancelled"):
                labels = {"complete": "Complete", "failed": "Failed", "cancelled": "Cancelled"}
                self.result_tone = "ok" if outcome == "complete" else "warn"
                self.finish(str(message or labels[outcome])[:160])
                return
            fraction = event.get("fraction")
            self.fraction = fraction if isinstance(fraction, (int, float)) and 0 <= fraction <= 1 else None
            if isinstance(message, str):
                self.progress_text = message[:160]
        stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_progress)

    def poll_pid(self):
        if self.state != "loading":
            return False
        if not alive(self.args.pid):
            if self.watch_pid_only:
                self.finish()
                return False
            return False
        return True

    def finish(self, message=None):
        if self.state == "loading":
            self.state = "ready"
            self.ready_at = time.monotonic()
            if not self.shown:
                self.quit()
                return
            self.sub.set_text(message or self.args.done)

    def timed_out(self):
        if self.state == "loading":
            self.state = "ready"
            if not self.shown:
                self.quit()
                return False
            self.ready_at = time.monotonic() - 0.4   # leave quietly, no tick fanfare
            self.timeout = True
        return False

    # ---- animation ----
    def tick(self):
        now = time.monotonic()
        t = now - self.t0
        if self.state == "loading":
            dots = "." * (int(t * 2.5) % 4)
            suffix = dots if self.fraction is None else f" · {self.fraction:.0%}"
            self.sub.set_text(self.progress_text + suffix)
        if self.state == "ready" and self.leave_at is None and now - self.ready_at > self.args.hold and t > 1.1:
            self.leave_at = now
            self.state = "leaving"
        if self.leave_at is None:
            Gtk.Widget.set_opacity(self, ease_out(min(1, t / 0.22)))
        else:
            k = min(1, (now - self.leave_at) / 0.28)
            Gtk.Widget.set_opacity(self, max(0.0, 1.0 - ease_in(k)))
            if k >= 1:
                self.quit()
                return False
        for w in (self.bar, self.spin, self.prog):
            w.queue_draw()
        return True

    def quit(self):
        if getattr(self, "slot_file", None):
            try:
                os.unlink(self.slot_file)
            except OSError:
                pass
        if getattr(self, "proc", None):
            self.proc.force_exit()
        if Gtk.main_level() > 0:
            Gtk.main_quit()

    # ---- drawing ----
    def draw_bar(self, w, c):
        acc = rgba(w, "accent", (0.72, 0.96, 0.24))
        hi = rgba(w, "accent_hover", acc)
        h = w.get_allocated_height()
        t = time.monotonic() - self.t0
        c.save()
        # Intersect the bar strip with the card's inner rounded shape (1px inset from border)
        x0, y0, x1, y1, r = 1.0, 1.0, 6.0, float(h - 1), 11.0
        c.rectangle(x0, y0, x1 - x0, y1 - y0)
        c.clip()
        c.new_path()
        c.arc(x0 + r, y0 + r, r, math.pi, 1.5 * math.pi)
        c.arc(x0 + 40 - r, y0 + r, r, 1.5 * math.pi, 2 * math.pi)
        c.arc(x0 + 40 - r, y1 - r, r, 0, 0.5 * math.pi)
        c.arc(x0 + r, y1 - r, r, 0.5 * math.pi, math.pi)
        c.close_path()
        c.clip()
        c.set_source_rgba(*acc, 0.38)
        c.paint()
        # a bright segment travels up the bar while loading; the bar fills when ready
        if self.state == "loading":
            seg = h * 0.45
            y = h - ((t * 0.9) % 1.35) * (h + seg) / 1.0
            g = cairo_gradient(c, y, y + seg, hi, acc)
            c.rectangle(x0, y, x1 - x0, seg)
            c.set_source(g)
            c.fill()
        else:
            c.set_source_rgba(*acc, 1)
            c.paint()
        c.restore()
        return False

    def draw_spin(self, w, c):
        acc = rgba(w, "accent", (0.72, 0.96, 0.24))
        ok = rgba(w, "success", acc)
        dim = rgba(w, "border", (0.3, 0.3, 0.3))
        cx, cy, r = 14, 14, 10
        c.set_line_width(3)
        c.set_line_cap(1)
        t = time.monotonic() - self.t0
        if self.state == "loading":
            c.set_source_rgba(*dim, 1)
            c.arc(cx, cy, r, 0, 2 * math.pi)
            c.stroke()
            a0 = t * 5.0
            sweep = math.pi * (0.55 + 0.35 * math.sin(t * 3))
            c.set_source_rgba(*acc, 1)
            c.arc(cx, cy, r, a0, a0 + sweep)
            c.stroke()
        else:
            k = min(1, (time.monotonic() - self.ready_at) / 0.25)
            ring = rgba(w, "warning", acc) if self.result_tone == "warn" else ok
            c.set_source_rgba(*ring, 1)
            c.arc(cx, cy, r, 0, 2 * math.pi * ease_out(k))
            c.stroke()
            if getattr(self, "timeout", False):
                return False
            if self.result_tone == "warn":
                c.move_to(9.5, 14.0)
                c.line_to(18.5, 14.0)
            else:
                c.move_to(8, 14.5)
                c.line_to(12.5, 19)
                c.line_to(20.5, 9.5)
            c.set_source_rgba(*ring, k)
            c.stroke()
        return False

    def draw_prog(self, w, c):
        acc = rgba(w, "accent", (0.72, 0.96, 0.24))
        cy = rgba(w, "cyan", acc)
        dim = rgba(w, "border", (0.3, 0.3, 0.3))
        width, h = w.get_allocated_width(), w.get_allocated_height()
        t = time.monotonic() - self.t0
        c.new_path()
        _pill(c, 0, 0, width, h)
        c.set_source_rgba(*dim, 0.8)
        c.fill()
        if self.state == "loading":
            if self.fraction is not None:
                c.save()
                _pill(c, 0, 0, width, h)
                c.clip()
                c.rectangle(0, 0, width * self.fraction, h)
                c.set_source_rgba(*acc, 1)
                c.fill()
                c.restore()
                return False
            seg = width * 0.34
            x = -seg + ((t * 0.85) % 1.0) * (width + seg)
            c.save()
            _pill(c, 0, 0, width, h)
            c.clip()
            g = cairo_gradient_x(c, x, x + seg, acc, cy)
            _pill(c, x, 0, seg, h)
            c.set_source(g)
            c.fill()
            c.restore()
        else:
            k = ease_out(min(1, (time.monotonic() - self.ready_at) / 0.25))
            _pill(c, 0, 0, width * k, h)
            c.set_source_rgba(*acc, 1)
            c.fill()
        return False


def _pill(c, x, y, w, h):
    r = h / 2
    c.new_sub_path()
    c.arc(x + r, y + r, r, math.pi / 2, 1.5 * math.pi)
    c.arc(x + max(w, 2 * r) - r, y + r, r, 1.5 * math.pi, 2.5 * math.pi)
    c.close_path()


def cairo_gradient(c, y0, y1, c0, c1):
    import cairo
    g = cairo.LinearGradient(0, y0, 0, y1)
    g.add_color_stop_rgba(0, *c0, 0.0)
    g.add_color_stop_rgba(0.5, *c0, 1.0)
    g.add_color_stop_rgba(1, *c1, 0.0)
    return g


def cairo_gradient_x(c, x0, x1, c0, c1):
    import cairo
    g = cairo.LinearGradient(x0, 0, x1, 0)
    g.add_color_stop_rgba(0, *c0, 0.0)
    g.add_color_stop_rgba(0.6, *c0, 1.0)
    g.add_color_stop_rgba(1, *c1, 1.0)
    return g


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("name")
    ap.add_argument("--icon", default="")
    ap.add_argument("--match", default="")
    ap.add_argument("--pid", type=int, default=0)
    ap.add_argument("--sub", default="Opening")
    ap.add_argument("--done", default="Ready")
    ap.add_argument("--delay", type=float, default=0.0)
    ap.add_argument("--hold", type=float, default=0.8)
    ap.add_argument("--instant", action="store_true")
    ap.add_argument("--progress-stdin", action="store_true")
    ap.add_argument("--tone", choices=("ok", "warn"), default="ok")
    ap.add_argument("--before-ids", default=None)
    ap.add_argument("--before-focus", type=int, default=None)
    ap.add_argument("--single-instance-id", default="")
    ap.add_argument("--timeout", type=float, default=30.0)
    args = ap.parse_args()
    if not os.environ.get("WAYLAND_DISPLAY"):
        return 0
    Toast(args)
    Gtk.main()
    return 0


if __name__ == "__main__":
    sys.exit(main())
