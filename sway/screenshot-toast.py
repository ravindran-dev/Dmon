#!/usr/bin/env python3
"""Dmon Capture: interactive screenshot toast with real Copy / Delete buttons.

Uses GTK3 + GtkLayerShell (overlay layer, top-right) to match the
Dmon Notify card while providing actual clickable Copy and Delete buttons.
"""
import json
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

sys.path.insert(0, os.path.expanduser("~/.local/share/dmon/lib"))
try:
    from dmon_theme import gtk_import as _gtk_import
except ImportError:
    def _gtk_import():
        return ""

CSS = """
window, .toast-root {
  background-color: transparent;
}
.toast-card {
  background-color: @bg1;
  border: 1px solid @border;
  border-radius: 14px;
  padding: 12px 14px;
}
.toast-title {
  color: @fg;
  font-family: "JetBrainsMono Nerd Font", monospace;
  font-size: 12.5px;
  font-weight: 700;
}
.toast-sub {
  color: @fg2;
  font-family: "JetBrainsMono Nerd Font", monospace;
  font-size: 11px;
}
.toast-thumb {
  border-radius: 6px;
}
.toast-btn {
  background-image: none;
  background-color: @surface;
  color: @fg;
  border: 1px solid @border;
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
  background-color: @elevated;
  border-color: @faint;
  color: @fg;
}
.toast-btn-primary {
  background-color: alpha(@accent, 0.10);
  border-color: alpha(@accent, 0.24);
}
.toast-btn-primary image { color: @accent; }
.toast-btn-danger {
  background-color: alpha(@error, 0.10);
  border-color: alpha(@error, 0.28);
  color: @error;
}
.toast-btn-danger:hover {
  background-color: alpha(@error, 0.26);
  border-color: alpha(@error, 0.62);
  color: @fg;
}
.toast-close {
  background-image: none;
  background-color: transparent;
  color: @fg3;
  border: none;
  border-radius: 6px;
  padding: 0 6px;
  min-width: 20px;
  min-height: 20px;
  font-size: 13px;
  box-shadow: none;
}
.toast-close:hover {
  background-color: alpha(@overlay, 0.08);
  color: @fg;
}
"""



def _estimate_mako_card_height(item):
    """Estimate rendered pixel height of a mako notification from its text & mako/config."""
    def _val(k):
        v = item.get(k)
        return str(v.get("data", "") if isinstance(v, dict) else (v or ""))
    summary = _val("summary").strip()
    body = _val("body").strip()
    # Estimate the wrapped text in the normal-width Dmon Notify card.
    chars_per_line = 35
    sum_lines = max(1, (len(summary) + chars_per_line - 1) // chars_per_line) if summary else 0
    body_lines = 0
    if body:
        for para in body.splitlines():
            body_lines += max(1, (len(para) + chars_per_line - 1) // chars_per_line)
    lines = min(4, sum_lines + body_lines)
    h = 32 + lines * 18
    return max(64, min(140, h))


def _mako_top_offset():
    """Compute exact TOP margin so screenshot toast sits 6px below active mako notifications."""
    try:
        res = subprocess.run(["makoctl", "list", "-j"], capture_output=True, text=True, timeout=0.6)
        if res.returncode == 0 and res.stdout.strip():
            parsed = json.loads(res.stdout)
            data = parsed.get("data") if isinstance(parsed, dict) else parsed
            items = data[0] if isinstance(data, list) and data and isinstance(data[0], list) else (data if isinstance(data, list) else [])
            if items:
                total = 6
                for it in items[:4]:
                    total += _estimate_mako_card_height(it) + 6
                return total
    except Exception:
        pass
    return 6


class ScreenshotToast(Gtk.Window):
    @staticmethod
    def _button_content(name, caption):
        row = Gtk.Box(spacing=6, halign=Gtk.Align.CENTER)
        image = Gtk.Image.new_from_icon_name(name, Gtk.IconSize.BUTTON)
        image.set_pixel_size(14)
        text = Gtk.Label(label=caption)
        row.pack_start(image, False, False, 0)
        row.pack_start(text, False, False, 0)
        return row, image, text

    def _sync_mako_offset(self):
        if not self.get_visible():
            return False
        target = _mako_top_offset()
        if target != self._last_top:
            # Smoothly ease towards target margin
            step = (target - self._last_top) * 0.45
            if abs(target - self._last_top) <= 2:
                self._last_top = target
            else:
                self._last_top = int(round(self._last_top + (step if abs(step) >= 1 else (1 if target > self._last_top else -1))))
            GtkLayerShell.set_margin(self, GtkLayerShell.Edge.TOP, self._last_top)
        return True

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
        GtkLayerShell.set_namespace(self, "dmon-capture-toast")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.TOP, True)
        GtkLayerShell.set_anchor(self, GtkLayerShell.Edge.RIGHT, True)
        self._last_top = _mako_top_offset()
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.TOP, self._last_top)
        GLib.timeout_add(50, self._sync_mako_offset)
        GtkLayerShell.set_margin(self, GtkLayerShell.Edge.RIGHT, 10)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.NONE)

        prov = Gtk.CssProvider()
        prov.load_from_data((_gtk_import() + CSS).encode())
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

        close_btn = Gtk.Button()
        close_btn.set_image(Gtk.Image.new_from_icon_name("window-close-symbolic", Gtk.IconSize.BUTTON))
        close_btn.get_accessible().set_name("Dismiss screenshot notification")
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
        self.copy_btn = Gtk.Button()
        copy_content, self.copy_icon, self.copy_caption = self._button_content("edit-copy-symbolic", "Copy")
        self.copy_btn.add(copy_content)
        self.copy_btn.get_accessible().set_name("Copy screenshot")
        self.copy_btn.get_style_context().add_class("toast-btn")
        self.copy_btn.get_style_context().add_class("toast-btn-primary")
        self.copy_btn.connect("clicked", self._on_copy)

        self.del_btn = Gtk.Button()
        delete_content, _, _ = self._button_content("user-trash-symbolic", "Delete")
        self.del_btn.add(delete_content)
        self.del_btn.get_accessible().set_name("Delete screenshot")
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
            self.copy_icon.set_from_icon_name("object-select-symbolic", Gtk.IconSize.BUTTON)
            self.copy_caption.set_text("Copied")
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
