#!/usr/bin/env python3
"""GRAPHITE interactive screenshot toast with real Copy / Delete buttons.

Uses GTK3 + GtkLayerShell (overlay layer, top-right) to match mako's
Graphite card while providing actual clickable Copy and Delete buttons.
"""
import os
import pathlib
import subprocess
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("GLib", "2.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, GdkPixbuf, GLib, Gtk, GtkLayerShell  # noqa: E402

CSS = b"""
window, .toast-root {
  background-color: transparent;
}
.toast-card {
  background-color: rgba(17, 17, 18, 0.95);
  border: 1.5px solid rgba(138, 138, 144, 0.85);
  border-radius: 12px;
  padding: 12px 14px;
}
.toast-title {
  color: #e4e4e6;
  font-family: "JetBrainsMono Nerd Font", monospace;
  font-size: 12.5px;
  font-weight: 700;
}
.toast-sub {
  color: #8a8a90;
  font-family: "JetBrainsMono Nerd Font", monospace;
  font-size: 11px;
}
.toast-thumb {
  border-radius: 6px;
}
.toast-btn {
  background-image: none;
  background-color: rgba(255, 255, 255, 0.08);
  color: #e4e4e6;
  border: 1px solid rgba(255, 255, 255, 0.14);
  border-radius: 9px;
  padding: 5px 14px;
  font-family: "JetBrainsMono Nerd Font", monospace;
  font-size: 11.5px;
  font-weight: 600;
  min-height: 26px;
  box-shadow: none;
  transition: background-color 150ms ease, border-color 150ms ease, color 150ms ease;
}
.toast-btn:hover {
  background-color: rgba(255, 255, 255, 0.17);
  border-color: rgba(207, 207, 210, 0.35);
  color: #ffffff;
}
.toast-btn-primary {
  background-color: rgba(255, 255, 255, 0.12);
  border-color: rgba(207, 207, 210, 0.26);
}
.toast-btn-danger {
  background-color: rgba(224, 92, 92, 0.10);
  border-color: rgba(224, 92, 92, 0.28);
  color: #f0b6b6;
}
.toast-btn-danger:hover {
  background-color: rgba(224, 92, 92, 0.26);
  border-color: rgba(224, 92, 92, 0.62);
  color: #ffe2e2;
}
.toast-close {
  background-image: none;
  background-color: transparent;
  color: #7d7d83;
  border: none;
  border-radius: 6px;
  padding: 0 6px;
  min-width: 20px;
  min-height: 20px;
  font-size: 13px;
  box-shadow: none;
}
.toast-close:hover {
  background-color: rgba(255, 255, 255, 0.08);
  color: #e4e4e6;
}
"""


class ScreenshotToast(Gtk.Window):
    def __init__(self, image_path: pathlib.Path):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.path = image_path
        self._timer_id = None

        self.set_decorated(False)
        self.set_app_paintable(True)
        visual = self.get_screen().get_rgba_visual()
        if visual is not None:
            self.set_visual(visual)

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "notifications")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.TOP, True)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.RIGHT, True)
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.TOP, 6)
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.RIGHT, 10)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.NONE)

        prov = Gtk.CssProvider()
        prov.load_from_data(CSS)
        Gtk.StyleContext.add_provider_for_screen(
            Gdk.Screen.get_default(), prov, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )

        card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        card.get_style_context().add_class("toast-card")

        try:
            pb = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(self.path), 58, 58, True)
            img = Gtk.Image.new_from_pixbuf(pb)
            img.get_style_context().add_class("toast-thumb")
            card.pack_start(img, False, False, 0)
        except Exception:
            pass

        right = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.title_lbl = Gtk.Label(label="Screenshot saved")
        self.title_lbl.set_xalign(0.0)
        self.title_lbl.get_style_context().add_class("toast-title")
        hdr.pack_start(self.title_lbl, True, True, 0)

        close_btn = Gtk.Button(label="×")
        close_btn.get_style_context().add_class("toast-close")
        close_btn.connect("clicked", lambda *_: Gtk.main_quit())
        hdr.pack_end(close_btn, False, False, 0)
        right.pack_start(hdr, False, False, 0)

        self.sub_lbl = Gtk.Label(label=self.path.name)
        self.sub_lbl.set_xalign(0.0)
        self.sub_lbl.set_max_width_chars(30)
        self.sub_lbl.get_style_context().add_class("toast-sub")
        right.pack_start(self.sub_lbl, False, False, 0)

        actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.copy_btn = Gtk.Button(label="\U000F018F  Copy")
        self.copy_btn.get_style_context().add_class("toast-btn")
        self.copy_btn.get_style_context().add_class("toast-btn-primary")
        self.copy_btn.connect("clicked", self._on_copy)

        self.del_btn = Gtk.Button(label="\U000F01B4  Delete")
        self.del_btn.get_style_context().add_class("toast-btn")
        self.del_btn.get_style_context().add_class("toast-btn-danger")
        self.del_btn.connect("clicked", self._on_delete)

        actions.pack_start(self.copy_btn, False, False, 0)
        actions.pack_start(self.del_btn, False, False, 0)
        right.pack_start(actions, False, False, 0)

        card.pack_start(right, True, True, 0)
        self.add(card)

        self.add_events(Gdk.EventMask.ENTER_NOTIFY_MASK | Gdk.EventMask.LEAVE_NOTIFY_MASK)
        self.connect("enter-notify-event", lambda *_: self._cancel_timer())
        self.connect("leave-notify-event", lambda *_: self._arm_timer(6000))
        self.connect("destroy", lambda *_: Gtk.main_quit())
        self._arm_timer(9000)

    def _arm_timer(self, ms: int):
        self._cancel_timer()
        self._timer_id = GLib.timeout_add(ms, lambda: (Gtk.main_quit(), False)[1])

    def _cancel_timer(self):
        if self._timer_id is not None:
            GLib.source_remove(self._timer_id)
            self._timer_id = None

    def _on_copy(self, *_):
        if self.path.is_file():
            with open(self.path, "rb") as f:
                subprocess.run(["wl-copy"], stdin=f, check=False)
            self.copy_btn.set_label("\U000F012C  Copied")
            self.copy_btn.set_sensitive(False)
            self._arm_timer(1200)

    def _on_delete(self, *_):
        try:
            self.path.unlink()
        except FileNotFoundError:
            pass
        self.title_lbl.set_text("Screenshot deleted")
        self.copy_btn.set_sensitive(False)
        self.del_btn.set_sensitive(False)
        self._arm_timer(900)


def main():
    if len(sys.argv) < 2:
        return
    p = pathlib.Path(sys.argv[1])
    if not p.is_file():
        return
    # Replace any previous open toast
    pid_file = pathlib.Path(os.environ.get("XDG_RUNTIME_DIR") or "/tmp") / "graphite-shot-toast.pid"
    if pid_file.is_file():
        try:
            old = int(pid_file.read_text().strip())
            if old != os.getpid():
                os.kill(old, 15)
        except Exception:
            pass
    try:
        pid_file.write_text(str(os.getpid()))
    except OSError:
        pass

    win = ScreenshotToast(p)
    win.show_all()
    Gtk.main()


if __name__ == "__main__":
    main()
