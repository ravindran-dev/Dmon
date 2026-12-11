#!/usr/bin/env python3
"""Hello Dmon - a GTK app that follows the active Dmon theme."""
import os
import sys

for lib in ("/usr/share/dmon/lib", os.path.expanduser("~/.local/share/dmon/lib")):
    if os.path.isfile(os.path.join(lib, "dmon_theme.py")):
        sys.path.insert(0, lib)
import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk  # noqa: E402

try:
    from dmon_theme import hex_
except ImportError:
    def hex_(name: str) -> str:
        return {"bg0": "#090B0E", "fg": "#F4F6F8", "accent": "#B8F53D"}.get(name, "#F4F6F8")

CSS = f"""
window {{ background: {hex_('bg0')}; color: {hex_('fg')}; }}
label.title {{ font-size: 22px; font-weight: 700; color: {hex_('accent')}; }}
"""


def main() -> int:
    prov = Gtk.CssProvider()
    prov.load_from_data(CSS.encode())
    win = Gtk.Window(title="Hello Dmon")
    win.get_style_context().add_provider_for_screen(win.get_screen(), prov, 800)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, margin=24)
    title = Gtk.Label(label="Hello Dmon")
    title.get_style_context().add_class("title")
    box.add(title)
    box.add(Gtk.Label(label="Built with the Dmon SDK."))
    win.add(box)
    win.connect("destroy", Gtk.main_quit)
    win.show_all()
    Gtk.main()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
