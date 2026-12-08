"""Dmon's outline symbols for the Command Hub's fixed actions."""
from functools import lru_cache

from gi.repository import Gdk, GdkPixbuf, Gtk

SYMBOLS = {
    "utilities-terminal-symbolic": "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M7 8l4 4-4 4 M13 16h4",
    "folder-symbolic": "M3 6a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z M3 10h18",
    "web-browser-symbolic": "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z M2 12h20 M12 2c6 6 6 14 0 20-6-6-6-14 0-20Z",
    "preferences-system-symbolic": "M20 12l1-2-2-3-2 .4-2-1.2-.7-2.2h-4.6L9 6.2 7 7.4 5 7l-2 3 1 2-1 2 2 3 2-.4 2 1.2.7 2.2h4.6l.7-2.2 2-1.2 2 .4 2-3Z M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z",
    "applications-graphics-symbolic": "M12 3a9 9 0 1 0 0 18h1a1.8 1.8 0 0 0 1.3-3.1 2.1 2.1 0 0 1 1.5-3.6H18a3 3 0 0 0 3-3c0-4.5-4-8.3-9-8.3Z M7.5 10h.01 M10 6.9h.01 M14.2 6.6h.01 M17.5 9.2h.01",
    "utilities-system-monitor-symbolic": "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M5 13h3l3-5 3 8 2-3h3",
    "preferences-desktop-symbolic": "M4 6h16 M4 12h16 M4 18h16 M8 4v4 M15 10v4 M10 16v4",
    "image-x-generic-symbolic": "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Z M4 16l5-5 4 4 3-3 4 4 M15.5 8h.01",
    "input-keyboard-symbolic": "M4 6h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Z M6 10h.01 M10 10h.01 M14 10h.01 M18 10h.01 M7 14h10",
    "dialog-information-symbolic": "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20Z M12 10.5v6 M12 7.5h.01",
    "computer-symbolic": "M9 3v2 M15 3v2 M9 19v2 M15 19v2 M3 9h2 M3 15h2 M19 9h2 M19 15h2 M7 5h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Z M9 9h6v6H9Z",
    "system-lock-screen-symbolic": "M7 11V8a5 5 0 0 1 10 0v3 M6 11h12a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2Z M12 15v2",
    "weather-clear-night-symbolic": "M21 13.2A9 9 0 1 1 10.8 3a8 8 0 0 0 10.2 10.2Z",
    "system-log-out-symbolic": "M14 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h8 M10 12h11 M17 8l4 4-4 4",
    "system-reboot-symbolic": "M20 6v5h-5 M20 11a8 8 0 1 0-1.8 6.6",
    "system-shutdown-symbolic": "M12 2v10 M17.7 5.8a8 8 0 1 1-11.4 0",
    "view-grid-symbolic": "M4 4h6v6H4Z M14 4h6v6h-6Z M4 14h6v6H4Z M14 14h6v6h-6Z",
    "window-close-symbolic": "M6 6l12 12 M18 6 6 18",
    "go-next-symbolic": "M9 5l7 7-7 7",
    "go-previous-symbolic": "M15 5l-7 7 7 7",
    "go-up-symbolic": "M5 15l7-7 7 7",
    "go-down-symbolic": "M5 9l7 7 7-7",
    "list-remove-symbolic": "M5 12h14",
    "object-select-symbolic": "M4 12l5 5L20 6",
    "non-starred-symbolic": "M12 3l2.7 5.8 6.3.8-4.6 4.5 1.1 6.2-5.5-3-5.5 3 1.1-6.2L3 9.6l6.3-.8Z",
}
SYMBOLS["starred-symbolic"] = SYMBOLS["non-starred-symbolic"]


@lru_cache(maxsize=96)
def surface(name, size, color, scale):
    fill = color if name == "starred-symbolic" else "none"
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">'
           f'<path d="{SYMBOLS[name]}" fill="{fill}" stroke="{color}" stroke-width="1.75" '
           f'stroke-linecap="round" stroke-linejoin="round"/></svg>')
    loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
    loader.set_size(size * scale, size * scale)
    loader.write(svg.encode())
    loader.close()
    return Gdk.cairo_surface_create_from_pixbuf(loader.get_pixbuf(), scale, None)


def symbol(name, size, colors, tone="", scale=1):
    color = colors[{"lime": "accent", "amber": "warning", "blue": "info",
                    "violet": "magenta", "mint": "success", "danger": "error",
                    "fg": "fg", "on_accent": "on_accent"}.get(tone, "fg2")]
    return Gtk.Image.new_from_surface(surface(name, size, color, scale))
