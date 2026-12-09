#!/usr/bin/env python3
"""Dmon Launch: a bottom-right "app is opening" toast.

Slides in from the right, shows the app with an animated left bar, a spinner and
a sweeping progress line (all in the active Dmon theme), then turns into a tick
and slides away as soon as the app's window appears.

    launch-toast.py NAME [--icon ICON] [--match id1,id2] [--timeout SECONDS]
"""
import argparse
import json
import math
import os
import sys
import time

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, Gio, GLib, Gtk, GtkLayerShell  # noqa: E402

sys.path.insert(0, os.path.expanduser("~/.local/share/dmon/lib"))
try:
    from dmon_theme import gtk_import as _gtk_import
except ImportError:
    def _gtk_import():
        return ""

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


class Toast(Gtk.Window):
    def __init__(self, args):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.args = args
        self.tokens = [t.strip().lower() for t in args.match.split(",") if len(t.strip()) >= 3]
        self.t0 = time.monotonic()
        self.state = "loading"          # loading -> ready -> leaving
        self.ready_at = 0.0
        self.leave_at = None
        self.slot = self.claim_slot()
        self.right = -W - 40            # animated layer-shell margin

        self.set_app_paintable(True)
        screen = self.get_screen()
        if screen.get_rgba_visual():
            self.set_visual(screen.get_rgba_visual())
        prov = Gtk.CssProvider()
        prov.load_from_data(CSS.encode())
        Gtk.StyleContext.add_provider_for_screen(screen, prov, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.get_style_context().add_class("launch-root")

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "dmon-launch")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.NONE)
        GtkLayerShell.set_exclusive_zone(self, -1)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.BOTTOM, True)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.RIGHT, True)
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.BOTTOM, EDGE + self.slot * (H + GAP))
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.RIGHT, self.right)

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
        self.sub = Gtk.Label(label="Opening", xalign=0)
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

        self.show_all()
        GLib.timeout_add(16, self.tick)
        GLib.timeout_add(int(args.timeout * 1000), self.timed_out)
        self.watch_windows()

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
                chosen = name if name and theme.has_icon(name) else "application-x-executable"
                img.set_from_icon_name(chosen, Gtk.IconSize.DND)
                img.set_pixel_size(36)
        except Exception:
            img.set_from_icon_name("application-x-executable", Gtk.IconSize.DND)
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

    def on_line(self, stream, res):
        try:
            line, _ = stream.read_line_finish_utf8(res)
        except GLib.Error:
            return
        if line is None:
            return
        try:
            ev = json.loads(line)
            c = ev.get("container") or {}
            ident = " ".join(filter(None, [
                (c.get("app_id") or "").lower(),
                ((c.get("window_properties") or {}).get("class") or "").lower()]))
            hit = any(t in ident for t in self.tokens)
            if ev.get("change") == "new" or (ev.get("change") == "focus" and hit):
                self.finish()
        except (ValueError, AttributeError):
            pass
        stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_line)

    def finish(self):
        if self.state == "loading":
            self.state = "ready"
            self.ready_at = time.monotonic()
            self.sub.set_text("Ready")

    def timed_out(self):
        if self.state == "loading":
            self.state = "ready"
            self.ready_at = time.monotonic() - 0.4   # leave quietly, no tick fanfare
            self.timeout = True
        return False

    # ---- animation ----
    def tick(self):
        now = time.monotonic()
        t = now - self.t0
        if self.state == "loading":
            dots = "." * (int(t * 2.5) % 4)
            self.sub.set_text("Opening" + dots)
        if self.state == "ready" and self.leave_at is None and now - self.ready_at > 0.8:
            self.leave_at = now
            self.state = "leaving"
        if self.leave_at is None:
            self.right = -W - 40 + (EDGE + W + 40) * ease_out(min(1, t / 0.38))
        else:
            k = min(1, (now - self.leave_at) / 0.28)
            self.right = EDGE - (W + 40 + EDGE) * ease_in(k)
            if k >= 1:
                self.quit()
                return False
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.RIGHT, int(self.right))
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
        Gtk.main_quit()

    # ---- drawing ----
    def draw_bar(self, w, c):
        acc = rgba(w, "accent", (0.72, 0.96, 0.24))
        hi = rgba(w, "accent_hover", acc)
        h = w.get_allocated_height()
        t = time.monotonic() - self.t0
        c.save()
        c.rectangle(0, 0, 6, h)
        c.clip()
        c.new_path()
        r = 12
        c.arc(r, r, r, math.pi, 1.5 * math.pi)
        c.arc(r + 40, r, r, 1.5 * math.pi, 2 * math.pi)
        c.arc(r + 40, h - r, r, 0, 0.5 * math.pi)
        c.arc(r, h - r, r, 0.5 * math.pi, math.pi)
        c.close_path()
        c.set_source_rgba(*acc, 0.38)
        c.fill()
        # a bright segment travels up the bar while loading; the bar fills when ready
        if self.state == "loading":
            seg = h * 0.45
            y = h - ((t * 0.9) % 1.35) * (h + seg) / 1.0 + 0
            g = cairo_gradient(c, y, y + seg, hi, acc)
            c.rectangle(0, y, 6, seg)
            c.set_source(g)
            c.fill()
        else:
            c.rectangle(0, 0, 6, h)
            c.set_source_rgba(*acc, 1)
            c.fill()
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
            c.set_source_rgba(*ok, 1)
            c.arc(cx, cy, r, 0, 2 * math.pi * ease_out(k))
            c.stroke()
            if getattr(self, "timeout", False):
                return False
            c.move_to(8, 14.5)
            c.line_to(12.5, 19)
            c.line_to(20.5, 9.5)
            c.set_source_rgba(*ok, k)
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
    ap.add_argument("--timeout", type=float, default=15.0)
    args = ap.parse_args()
    if not os.environ.get("WAYLAND_DISPLAY"):
        return 0
    Toast(args)
    Gtk.main()
    return 0


if __name__ == "__main__":
    sys.exit(main())
