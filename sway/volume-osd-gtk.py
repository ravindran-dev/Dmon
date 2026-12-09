#!/usr/bin/env python3
"""GRAPHITE volume OSD - a small pill shown on the volume / mute keys.

    [ 󰕾  ━━━━━━━━━━━━━━━━━━──────────   65 ]

Reads lines from stdin (fed through a FIFO by volume-osd.sh, launched once by
volume-osd-daemon.sh - one long-lived window, so key repeats just update it):
    "<percent> <muted 0|1>"     e.g. "65 0"   (plain "<percent>" still works)

Design notes
* Shows with a fade + 8px slide-up, the track animates to the new value,
  and it HIDES BY UNMAPPING (window.hide()) after the fade-out. The old OSD
  only set opacity 0, so its surface stayed mapped and swayfx kept drawing a
  shadow/glow around an invisible box.
* No compositor effects (no swayfx layer_effects for "volume-osd"): the pill
  draws its own rounded body and soft shadow, so there is never a square
  halo larger than the pill.
"""
import math
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, GLib, Gtk, GtkLayerShell
import sys as _sys, os as _os
_sys.path.insert(0, _os.path.expanduser("~/.local/share/dmon/lib"))
try:
    from dmon_theme import rgb as _rgb, tokens as _tokens
except ImportError:  # Dmon Core not installed: keep the Void defaults
    _V = {"fg": "#F4F6F8", "fg2": "#A4ADB8", "fg3": "#747E8A", "accent": "#B8F53D", "bg1": "#101419", "surface": "#181D24", "faint": "#46505C"}
    _tokens = None
    def _rgb(n):
        h = _V.get(n, "#F4F6F8").lstrip("#"); return tuple(int(h[i:i+2], 16) / 255 for i in (0, 2, 4))


TIMEOUT_MS = 1300
FADE_MS = 140
PANEL_W, PANEL_H = 300, 56
SHADOW = 18                      # transparent margin the drawn shadow lives in
MARGIN_BOTTOM = 72

ICONS = [(0, "\U000F057F"), (34, "\U000F0580"), (67, "\U000F057E")]   # 󰕿 󰖀 󰕾
ICON_MUTED = "\U000F075F"                                              # 󰝟

def palette():
    if _tokens is not None:
        _tokens.cache_clear()
    return {name: _rgb(name) for name in ("bg1", "fg", "fg3", "accent", "faint")}


def ease_out(t):
    return 1 - (1 - t) ** 3


class VolumeOSD(Gtk.Window):
    def __init__(self):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.set_decorated(False)
        self.set_resizable(False)
        self.set_app_paintable(True)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "volume-osd")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.BOTTOM, True)
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.BOTTOM, MARGIN_BOTTOM - SHADOW)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.NONE)
        GtkLayerShell.set_exclusive_zone(self, -1)

        self.area = Gtk.DrawingArea()
        self.area.set_size_request(PANEL_W + 2 * SHADOW, PANEL_H + 2 * SHADOW)
        self.area.connect("draw", self._draw)
        self.add(self.area)
        # pass clicks through: an OSD must never block what is under it
        self.connect("realize", self._click_through)

        self.value = 0.0          # drawn (animated)
        self.target = 0.0
        self.muted = False
        self.colors = palette()
        self.alpha = 0.0          # drawn opacity
        self.lift = 0.0           # slide-in offset (px)
        self._anim = None
        self._hide_timer = None
        self._fading_out = False

    def _click_through(self, *_):
        import cairo
        self.get_window().input_shape_combine_region(cairo.Region(), 0, 0)

    # ---- input ----------------------------------------------------------------
    def show_value(self, pct, muted):
        self.colors = palette()
        self.target = float(max(0, min(100, pct)))
        self.muted = muted
        self._fading_out = False
        if not self.get_visible():
            self.alpha, self.lift, self.value = 0.0, 8.0, self.target
            self.show_all()
        self._animate()
        if self._hide_timer is not None:
            GLib.source_remove(self._hide_timer)
        self._hide_timer = GLib.timeout_add(TIMEOUT_MS, self._start_hide)

    def _start_hide(self):
        self._hide_timer = None
        self._fading_out = True
        self._animate()
        return False

    # ---- animation --------------------------------------------------------------
    def _animate(self):
        start = (self.value, self.alpha, self.lift)
        goal_alpha = 0.0 if self._fading_out else 1.0
        goal_lift = 4.0 if self._fading_out else 0.0
        t0 = time.monotonic()
        if self._anim is not None:
            GLib.source_remove(self._anim)

        def step():
            t = min(1.0, (time.monotonic() - t0) * 1000 / FADE_MS)
            e = ease_out(t)
            self.value = start[0] + (self.target - start[0]) * e
            self.alpha = start[1] + (goal_alpha - start[1]) * e
            self.lift = start[2] + (goal_lift - start[2]) * e
            self.area.queue_draw()
            if t >= 1.0:
                self._anim = None
                if self._fading_out:
                    self.hide()          # UNMAP: nothing left for the compositor to draw
                return False
            return True
        self._anim = GLib.timeout_add(12, step)

    # ---- drawing ---------------------------------------------------------------------
    @staticmethod
    def _rounded(cr, x, y, w, h, r):
        cr.new_sub_path()
        cr.arc(x + w - r, y + r, r, -math.pi / 2, 0)
        cr.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
        cr.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
        cr.arc(x + r, y + r, r, math.pi, 3 * math.pi / 2)
        cr.close_path()

    def _draw(self, _w, cr):
        import cairo
        cr.set_operator(cairo.OPERATOR_SOURCE)
        cr.set_source_rgba(0, 0, 0, 0)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)
        a = self.alpha
        if a <= 0.001:
            return False
        x, y = SHADOW, SHADOW + self.lift
        w, h, r = PANEL_W, PANEL_H, PANEL_H / 2

        # soft shadow, hugging the pill (never a square box)
        for i in range(10, 0, -1):
            self._rounded(cr, x - i, y - i + 3, w + 2 * i, h + 2 * i, r + i)
            cr.set_source_rgba(0, 0, 0, 0.022 * a)
            cr.fill()

        self._rounded(cr, x, y, w, h, r)
        cr.set_source_rgba(*self.colors["bg1"], 0.97 * a)
        cr.fill_preserve()
        cr.set_source_rgba(*self.colors["fg"], 0.09 * a)
        cr.set_line_width(1)
        cr.stroke()

        # icon
        pct = self.target
        glyph = ICON_MUTED if self.muted or pct == 0 else [g for lo, g in ICONS if pct >= lo][-1]
        tc = self.colors["fg3" if self.muted else "fg"]
        cr.select_font_face("JetBrainsMono Nerd Font")
        cr.set_font_size(20)
        cr.set_source_rgba(*tc, a)
        ext = cr.text_extents(glyph)
        cr.move_to(x + 22 - ext.x_bearing, y + h / 2 - ext.y_bearing - ext.height / 2)
        cr.show_text(glyph)

        # value
        label = "mute" if self.muted else f"{round(self.value):d}"
        cr.set_font_size(14)
        ext = cr.text_extents(label)
        cr.move_to(x + w - 22 - ext.x_advance, y + h / 2 - ext.y_bearing - ext.height / 2)
        cr.show_text(label)

        # track + fill
        tx, tw, th = x + 56, w - 56 - 64, 6
        ty = y + h / 2 - th / 2
        self._rounded(cr, tx, ty, tw, th, th / 2)
        cr.set_source_rgba(*self.colors["fg"], 0.10 * a)
        cr.fill()
        fw = tw * max(0.0, min(1.0, self.value / 100.0))
        if fw >= th:
            self._rounded(cr, tx, ty, fw, th, th / 2)
            cr.set_source_rgba(*self.colors["faint" if self.muted else "accent"], a)
            cr.fill()
        return False


def watch_stdin(osd):
    def on_line(source, condition):
        if condition & (GLib.IO_HUP | GLib.IO_ERR):
            return False
        line = source.readline()
        if not line:
            return False
        parts = line.split()
        if parts and parts[0].isdigit():
            osd.show_value(int(parts[0]), len(parts) > 1 and parts[1] == "1")
        return True
    GLib.io_add_watch(sys.stdin, GLib.IO_IN | GLib.IO_HUP, on_line)


def main():
    osd = VolumeOSD()
    watch_stdin(osd)
    Gtk.main()


if __name__ == "__main__":
    import warnings
    warnings.filterwarnings("ignore", category=DeprecationWarning)
    main()
