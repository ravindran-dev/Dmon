"""Place Dmon popups before mapping and reveal them with frame-clock motion."""
import os
from pathlib import Path
import sys
import tomllib

import cairo
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, GLib, Gtk, GtkLayerShell

SCRIPTS_DIR = Path(__file__).resolve().parents[1] / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
import bar_anchor


def _motion_enabled():
    settings = Gtk.Settings.get_default()
    if settings is not None and not settings.get_property("gtk-enable-animations"):
        return False
    base = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    try:
        with (base / "dmon/config.toml").open("rb") as config:
            return tomllib.load(config).get("appearance", {}).get("motion", "full") == "full"
    except (OSError, ValueError, AttributeError):
        return True


def _placement(window):
    """Use the selected output's logical geometry, never an unmapped GTK allocation."""
    display = window.get_display()
    output = bar_anchor.active_output()
    monitor = GtkLayerShell.get_monitor(window)
    if monitor is None and output is not None:
        rect = output["rect"]
        monitor = display.get_monitor_at_point(rect["x"] + rect["width"] // 2,
                                               rect["y"] + rect["height"] // 2)
    monitor = monitor or display.get_primary_monitor() or display.get_monitor(0)
    if monitor is None:
        return 1920, None
    GtkLayerShell.set_monitor(window, monitor)
    geometry = monitor.get_geometry()
    extent = None
    if output and (geometry.x, geometry.y) == (output["rect"]["x"], output["rect"]["y"]):
        extent = next((layer["extent"] for layer in output.get("layer_shell_surfaces", [])
                       if layer.get("namespace") == "waybar" and layer.get("layer") == "top"), None)
    return geometry.width, extent


def _margin_end(width, center, panel_width, edge):
    edge = min(edge, max(0, (width - panel_width) // 2))
    return max(edge, min(round(width - center - panel_width / 2), width - panel_width - edge))


def _leave_bar_clickable(window, bar_height, bottom=False):
    def update(widget, _data=None):
        surface = widget.get_window()
        if surface is None:
            return
        width = widget.get_allocated_width()
        height = widget.get_allocated_height()
        if height > bar_height and width > 1:
            region = cairo.Region(cairo.RectangleInt(0, 0 if bottom else bar_height,
                                                      width, height - bar_height))
            surface.input_shape_combine_region(region, 0, 0)

    window.connect("size-allocate", update)
    window.connect("map", update)


def _ease_out(t):
    return 1 - (1 - t) ** 5


def _ensure_transparent(window, panel=None, *, prefer_dark=True):
    """Clear the root layer-shell window to alpha=0 and realize CSS before mapping."""
    settings = Gtk.Settings.get_default()
    if settings is not None:
        settings.set_property("gtk-application-prefer-dark-theme", prefer_dark)

    if not getattr(window, "_au_clear_hook", False):
        window._au_clear_hook = True
        import cairo

        def _clear(_w, cr):
            cr.save()
            cr.set_operator(cairo.OPERATOR_CLEAR)
            cr.paint()
            cr.restore()
            return False

        window.connect("draw", _clear)
    window.override_background_color(Gtk.StateFlags.NORMAL, Gdk.RGBA(0, 0, 0, 0))
    window.set_opacity(1.0)
    if panel is not None:
        panel.set_opacity(0.0)
    if not window.get_realized():
        window.realize()


def _reveal(panel, top, slide_px, duration_ms):
    if not _motion_enabled() or duration_ms <= 0:
        panel.set_margin_top(top)
        panel.set_opacity(1.0)
        return

    # A short rise stays below the bar throughout and retains the horizontal anchor.
    slide = min(slide_px, 6) if panel.get_valign() == Gtk.Align.START else 0
    panel.set_margin_top(top + slide)
    panel.set_opacity(0.0)
    start_time = None
    duration_us = duration_ms * 1000

    def tick(widget, clock):
        nonlocal start_time
        now = clock.get_frame_time()
        if start_time is None:
            start_time = now
        t = min(1.0, (now - start_time) / duration_us)
        eased = _ease_out(t)
        widget.set_opacity(eased)
        margin = top + round(slide * (1 - eased))
        if widget.get_margin_top() != margin:
            widget.set_margin_top(margin)
        return t < 1.0

    tick_id = panel.add_tick_callback(tick)

    def finish_if_idle():
        if panel.get_mapped() and panel.get_opacity() < 1.0:
            panel.remove_tick_callback(tick_id)
            panel.set_margin_top(top)
            panel.set_opacity(1.0)
        return False

    GLib.timeout_add(duration_ms + 250, finish_if_idle)


def show_at_button(window, panel, bar_height, fallback_gap, slide_px=6,
                   duration_ms=145, edge=10, anchor_key=None):
    GtkLayerShell.set_exclusive_zone(window, -1)
    width, extent = _placement(window)
    _ensure_transparent(window, panel)
    panel.show_all()
    key = bar_anchor.resolve_button_key(anchor_key=anchor_key)
    center = bar_anchor.button_center_x(key, width, extent=extent)
    _, natural = panel.get_preferred_width()
    panel_width = natural - panel.get_margin_start() - panel.get_margin_end()
    if center is None:
        panel.set_margin_end(min(fallback_gap, max(0, width - panel_width)))
    else:
        panel.set_margin_end(_margin_end(width, center, panel_width, edge))

        def align_allocated(widget, allocation):
            if allocation.width <= 1:
                return
            current_width = window.get_allocated_width() if window.get_mapped() else width
            current_center = center
            if key != "media" and not key.startswith("ai-"):
                current_center += current_width - width
            margin = _margin_end(current_width, current_center, allocation.width, edge)
            if widget.get_margin_end() != margin:
                widget.set_margin_end(margin)

        panel.connect("size-allocate", align_allocated)
    top = extent["y"] + extent["height"] + 6 if extent else bar_height
    _leave_bar_clickable(window, max(0, top - 6))
    _reveal(panel, top, slide_px, duration_ms)
    window.show()
    _timing("placed (button)")


show_at_pointer = show_at_button


def show_centered(window, panel, top, slide_px=6, duration_ms=145, below_bar=False):
    GtkLayerShell.set_exclusive_zone(window, -1)
    _, extent = _placement(window)
    _ensure_transparent(window, panel)
    panel.show_all()
    bar_bottom = extent["y"] + extent["height"] if extent else 42
    if below_bar:
        top = bar_bottom + 6
    _leave_bar_clickable(window, bar_bottom)
    _reveal(panel, top, slide_px, duration_ms)
    window.show()


def _timing(what):
    """GRAPHITE_POPUP_TIMING=<file>: append '<epoch> <what>' (latency checks)."""
    import time
    path = os.environ.get("GRAPHITE_POPUP_TIMING")
    if path:
        with open(path, "a") as f:
            f.write(f"{time.time():.4f} {what}\n")
