#!/usr/bin/env python3
"""Dmon power-profile popup: a card in the middle of the screen for a moment.

    power-osd.py performance|balanced|power-saver [--png FILE]

The fan shows the profile: more blades and a faster spin mean more power.
Started by power-mode.py whenever the profile changes; a newer popup replaces
the one still on screen. It takes no keyboard or mouse input.
"""
import fcntl
import math
import os
import signal
import sys
import time

import cairo

sys.path.insert(0, os.path.expanduser("~/.local/share/dmon/lib"))
try:
    from dmon_theme import rgb, tokens  # noqa: F401
except ImportError:  # Dmon Core not installed
    def rgb(name):
        value = {"fg": "#E4E4E6", "fg2": "#A8A8AD", "bg1": "#111112", "accent": "#B8F53D"}[name].lstrip("#")
        return tuple(int(value[i:i + 2], 16) / 255 for i in (0, 2, 4))

# name shown, line below it, fan blades, turns per second
PROFILES = {
    "performance": ("Performance mode", "Full speed", 9, 1.5),
    "balanced": ("Balanced mode", "Everyday use", 6, 0.8),
    "power-saver": ("Power saver mode", "Longer battery life", 3, 0.35),
}
CARD = 260
SHADOW = 24
SIZE = CARD + 2 * SHADOW
VISIBLE_S = 1.8
FADE_IN_S = 0.14
FADE_OUT_S = 0.28
RUNTIME = os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/runtime-{os.getuid()}"
PID_FILE = os.path.join(RUNTIME, "dmon-power-osd.pid")


def blade(cr, radius):
    """One swept fan blade pointing up from the hub: straight leading edge, curved back."""
    cr.move_to(0, -radius * 0.20)
    cr.curve_to(-radius * 0.04, -radius * 0.48, -radius * 0.05, -radius * 0.76, 0, -radius)
    cr.curve_to(radius * 0.36, -radius * 0.86, radius * 0.46, -radius * 0.46, radius * 0.07, -radius * 0.19)
    cr.close_path()


def centred_text(cr, text, size, y, weight):
    cr.select_font_face("sans-serif", cairo.FONT_SLANT_NORMAL, weight)
    cr.set_font_size(size)
    extents = cr.text_extents(text)
    cr.move_to((SIZE - extents.width) / 2 - extents.x_bearing, y)
    cr.show_text(text)


def draw_card(cr, profile, angle, alpha=1.0):
    title, subtitle, blades, _speed = PROFILES[profile]
    cr.push_group()

    def rounded(x, y, w, h, r):
        cr.new_sub_path()
        for cx, cy, start in ((x + w - r, y + r, -0.5), (x + w - r, y + h - r, 0), (x + r, y + h - r, 0.5),
                              (x + r, y + r, 1)):
            cr.arc(cx, cy, r, start * math.pi, (start + 0.5) * math.pi)
        cr.close_path()

    cr.save()
    cr.rectangle(0, 0, SIZE, SIZE)
    rounded(SHADOW, SHADOW, CARD, CARD, 26)
    cr.set_fill_rule(cairo.FILL_RULE_EVEN_ODD)
    cr.clip()
    for spread in range(SHADOW, 0, -3):               # soft shadow, drawn so no compositor effect is needed
        rounded(SHADOW - spread, SHADOW - spread + 6, CARD + 2 * spread, CARD + 2 * spread, 26 + spread)
        cr.set_source_rgba(0, 0, 0, 0.035)
        cr.fill()
    cr.restore()
    rounded(SHADOW, SHADOW, CARD, CARD, 26)
    cr.set_source_rgba(*rgb("bg1"), 0.82)          # slightly see-through
    cr.fill_preserve()
    cr.set_source_rgb(*rgb("accent"))              # the active Dmon theme's colour
    cr.set_line_width(2)
    cr.stroke()

    cx, cy, ring = SIZE / 2, SHADOW + 102, 66
    cr.set_line_width(7)
    cr.set_source_rgb(*rgb("fg"))
    cr.arc(cx, cy, ring, 0, 2 * math.pi)
    cr.stroke()
    for number in range(blades):
        cr.save()
        cr.translate(cx, cy)
        cr.rotate(angle + number * 2 * math.pi / blades)
        blade(cr, ring - 15)
        cr.set_source_rgba(*rgb("fg"), 0.62)
        cr.fill()
        cr.restore()
    cr.set_source_rgb(*rgb("fg"))
    cr.arc(cx, cy, 6, 0, 2 * math.pi)
    cr.fill()

    cr.set_source_rgb(*rgb("fg"))
    centred_text(cr, title, 21, SHADOW + 210, cairo.FONT_WEIGHT_BOLD)
    cr.set_source_rgb(*rgb("fg2"))
    centred_text(cr, subtitle, 13, SHADOW + 234, cairo.FONT_WEIGHT_NORMAL)
    cr.pop_group_to_source()
    cr.paint_with_alpha(alpha)


def replace_running_popup():
    """Close the popup a previous change left on screen and take its place."""
    handle = os.open(PID_FILE, os.O_RDWR | os.O_CREAT, 0o600)
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        try:
            old = int(os.read(handle, 32) or 0)
            if old > 0:
                os.kill(old, signal.SIGTERM)
        except (OSError, ValueError):
            pass
        fcntl.flock(handle, fcntl.LOCK_EX)
    os.ftruncate(handle, 0)
    os.pwrite(handle, str(os.getpid()).encode(), 0)
    return handle                                      # the lock lasts while we run


def show(profile):
    import gi
    gi.require_version("Gtk", "3.0")
    gi.require_version("GtkLayerShell", "0.1")
    from gi.repository import GLib, Gtk, GtkLayerShell

    window = Gtk.Window(type=Gtk.WindowType.TOPLEVEL)
    window.set_app_paintable(True)
    visual = window.get_screen().get_rgba_visual()
    if visual:
        window.set_visual(visual)
    GtkLayerShell.init_for_window(window)              # no anchors: centred on the focused screen
    GtkLayerShell.set_namespace(window, "dmon-power-osd")
    GtkLayerShell.set_layer(window, GtkLayerShell.Layer.OVERLAY)
    GtkLayerShell.set_keyboard_mode(window, GtkLayerShell.KeyboardMode.NONE)
    GtkLayerShell.set_exclusive_zone(window, -1)
    window.set_size_request(SIZE, SIZE)

    started = time.monotonic()
    speed = PROFILES[profile][3]

    def on_draw(_widget, cr):
        elapsed = time.monotonic() - started
        alpha = max(0.0, min(1.0, elapsed / FADE_IN_S, (VISIBLE_S + FADE_OUT_S - elapsed) / FADE_OUT_S))
        cr.set_operator(cairo.OPERATOR_SOURCE)
        cr.set_source_rgba(0, 0, 0, 0)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)
        draw_card(cr, profile, elapsed * speed * 2 * math.pi, alpha)
        return True

    def tick():
        if time.monotonic() - started >= VISIBLE_S + FADE_OUT_S:
            Gtk.main_quit()
            return False
        window.queue_draw()
        return True

    def click_through(widget):
        widget.input_shape_combine_region(cairo.Region())

    window.connect("draw", on_draw)
    window.connect("realize", click_through)
    GLib.timeout_add(33, tick)
    window.show_all()
    Gtk.main()


def main(argv):
    if not argv or argv[0] not in PROFILES:
        print("usage: power-osd.py performance|balanced|power-saver [--png FILE]", file=sys.stderr)
        return 2
    if argv[1:2] == ["--png"] and len(argv) == 3:      # picture of the card, without a window
        surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, SIZE, SIZE)
        draw_card(cairo.Context(surface), argv[0], 0.0)
        surface.write_to_png(argv[2])
        return 0
    signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
    lock = replace_running_popup()
    try:
        show(argv[0])
    finally:
        os.close(lock)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
