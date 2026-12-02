"""
Manual fade+slide-in, since GTK3 (unlike GTK4/libadwaita) has no built-in
implicit transitions for a window's own show animation. Driven by
GLib.timeout_add on a monotonic clock (not a fixed frame count), so the
150ms duration is accurate regardless of tick jitter, and eased with a
standard ease-out cubic so it decelerates like a native macOS popover
rather than moving linearly.
"""
import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib


def _ease_out_cubic(t):
    return 1 - (1 - t) ** 5


def _ensure_transparent(window, panel=None):
    """Clear the root layer-shell window to alpha=0 and realize CSS before mapping."""
    from gi.repository import Gdk, Gtk

    settings = Gtk.Settings.get_default()
    if settings is not None:
        settings.set_property("gtk-application-prefer-dark-theme", True)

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


def fade_slide_in(window, panel, target_top_margin, slide_px=14, duration_ms=200, fps=120):
    """Animate window opacity 0->1 and the panel widget's own top margin
    (target - slide_px)->target over duration_ms. Animates the panel's
    widget margin rather than a layer-shell surface margin because the
    window itself is now a static, full-screen click-catching surface (see
    ui.py) - only the visible panel inside it should appear to slide."""
    start_time = GLib.get_monotonic_time()
    duration_us = duration_ms * 1000
    start_margin = target_top_margin - slide_px

    window.set_opacity(1.0)
    panel.set_opacity(0.0)
    panel.set_margin_top(start_margin)

    def _tick():
        elapsed = GLib.get_monotonic_time() - start_time
        t = min(1.0, elapsed / duration_us)
        eased = _ease_out_cubic(t)

        panel.set_opacity(eased)
        margin = round(start_margin + (target_top_margin - start_margin) * eased)
        panel.set_margin_top(margin)

        if t >= 1.0:
            panel.set_opacity(1.0)
            panel.set_margin_top(target_top_margin)
            return False
        return True

    GLib.timeout_add(int(1000 / fps), _tick)


def show_at_pointer(window, panel, bar_height, fallback_gap, slide_px=14, duration_ms=190, edge=10, anchor_key=None):
    """Show a full-screen popup with its panel centred under the clicked button.

    Waybar passes no click coordinates, but the popup's surface covers the
    output and maps under the cursor, so the first enter/motion event carries
    the click's x. That event takes ~100-140 ms, so when this popup has opened
    before, it appears IMMEDIATELY at its remembered position (a button barely
    moves between clicks) and only re-centres if the real pointer lands more
    than 40 px away (bar layout changed). First-ever open: wait for the pointer
    (up to 800 ms, panel invisible meanwhile), else a fixed right gap.
    """
    from gi.repository import Gdk, Gtk, GtkLayerShell

    # Ignore waybar's exclusive zone: otherwise sway starts this full-screen
    # surface *below* the bar and bar_height gets counted twice (~48px gap).
    GtkLayerShell.set_exclusive_zone(window, -1)
    state = {"placed": False, "pointer": False, "ids": []}
    panel.set_margin_end(fallback_gap)
    window.add_events(Gdk.EventMask.ENTER_NOTIFY_MASK | Gdk.EventMask.POINTER_MOTION_MASK)

    def screen_width():
        w = window.get_allocated_width()
        if w > 1:
            return w
        mon = Gdk.Display.get_default().get_monitor(0)
        return mon.get_geometry().width if mon else 1920

    def set_x(x):
        sw = screen_width()
        # real allocation, NOT preferred natural width (long labels report
        # ~760px natural while the panel is allocated its fixed ~300px)
        pw = panel.get_allocated_width()
        if pw <= 1:
            pw = panel.get_preferred_width()[0]
        right = max(edge, min(sw - (x + pw / 2), sw - pw - edge))
        panel.set_margin_end(int(right))
        window._anchor_x = x

    def place(x, how):
        if state["placed"]:
            return False
        state["placed"] = True
        if x is not None:
            set_x(x)
        fade_slide_in(window, panel, bar_height, slide_px, duration_ms, fps=120)
        _timing(f"placed ({how})")
        return False

    def on_event(_w, event):
        if state["pointer"]:
            return False
        state["pointer"] = True
        for hid in state["ids"]:
            window.disconnect(hid)
        target = Gtk.get_event_widget(event) or window
        x, _y = target.translate_coordinates(window, event.x, event.y)
        if x is None:
            return False
        _cache_anchor(x, anchor_key)
        if not state["placed"]:
            place(x, "pointer")
        elif abs(x - (getattr(window, "_anchor_x", None) or x)) > 4:
            set_x(x)            # dynamically align to the clicked button position
        return False

    state["ids"] = [window.connect("enter-notify-event", on_event),
                    window.connect("motion-notify-event", on_event)]
    _ensure_transparent(window, panel)
    window.show_all()
    cached = _cached_anchor(anchor_key)
    if cached is not None:
        GLib.idle_add(lambda: place(cached, "remembered"))
    GLib.timeout_add(800, lambda: place(None, "fallback"))


def recenter(window, panel, edge=10):
    """Re-centre a pointer-anchored panel after its content changed width
    (the first placement happens before async data has filled it in)."""
    x = getattr(window, "_anchor_x", None)
    if x is None:
        return
    screen_w = window.get_allocated_width()
    pw = panel.get_preferred_width()[0]
    panel.set_margin_end(int(max(edge, min(screen_w - (x + pw / 2), screen_w - pw - edge))))



def _anchor_file(anchor_key=None):
    import os
    import sys
    name = os.path.splitext(os.path.basename(sys.argv[0] or "popup"))[0]
    suffix = f"-{anchor_key}" if anchor_key else ""
    return os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), f"graphite-anchor-{name}{suffix}")


def _cache_anchor(x, anchor_key=None):
    try:
        with open(_anchor_file(anchor_key), "w") as f:
            f.write(str(int(x)))
    except OSError:
        pass


def _cached_anchor(anchor_key=None):
    try:
        with open(_anchor_file(anchor_key)) as f:
            return int(f.read().strip())
    except (OSError, ValueError):
        return None


def _timing(what):
    """GRAPHITE_POPUP_TIMING=<file>: append '<epoch> <what>' (latency checks)."""
    import os
    import time
    path = os.environ.get("GRAPHITE_POPUP_TIMING")
    if path:
        with open(path, "a") as f:
            f.write(f"{time.time():.4f} {what}\n")
