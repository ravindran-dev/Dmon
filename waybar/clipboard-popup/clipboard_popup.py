#!/usr/bin/env python3
"""Dmon Clip: clipboard history popup (Super+V, launcher "Dmon Clip").

History comes from cliphist (sway runs `wl-paste --watch cliphist store` for
text and images). Type to search, arrows to move, Enter or click copies the
entry back to the clipboard, Delete removes it, "Clear all" (pressed twice)
empties the history. Esc or a click outside closes; a second Super+V too.
Same warm-start/toggle architecture as the other Dmon popups.
"""
from __future__ import annotations

import fcntl
import math
import os
import re
import signal
import subprocess
import sys
import threading
from pathlib import Path

import cairo
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("GtkLayerShell", "0.1")
gi.require_version("GLibUnix", "2.0")
from gi.repository import Gdk, GdkPixbuf, GLib, GLibUnix, Gtk, GtkLayerShell, Pango  # noqa: E402

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
DATA = Path(os.environ.get("DMON_DATA") or
            (REPO if (REPO / "branding/themes").is_dir() else
             Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon"))
LIB = DATA / "core/lib" if (DATA / "core/lib/dmon_theme.py").is_file() else DATA / "lib"
sys.path[:0] = [str(HERE.parent / "scripts"), str(LIB)]

from dmon_theme import tokens  # noqa: E402
import popup_motion  # noqa: E402
import popup_warm as warm  # noqa: E402

PID = Path(warm.RUN) / "clipboard-popup.pid"
THUMBS = Path(warm.RUN) / "cliphist-thumbs"
WIDTH, HEIGHT, RADIUS = 640, 520, 24
SHOWN = 150                     # rows built at once; search reaches the whole history
THUMB_H = 72
IMAGE_RE = re.compile(r"^\[\[ binary data (.+?) (png|jpe?g|webp|gif|bmp)(?: (\d+)x(\d+))? \]\]$", re.I)
URL_RE = re.compile(r"^(https?|file)://\S+$")


def history() -> list[tuple[str, str]]:
    """[(raw cliphist line, preview text)], newest first."""
    try:
        out = subprocess.run(["cliphist", "list"], capture_output=True, text=True, timeout=5).stdout
    except (OSError, subprocess.TimeoutExpired):
        return []
    rows = []
    for line in out.split("\n"):
        if "\t" in line:
            rows.append((line, line.split("\t", 1)[1]))
    return rows


def describe(preview: str) -> tuple[str, str, str | None]:
    """(kind, text shown, image extension)"""
    m = IMAGE_RE.match(preview.strip())
    if m:
        size, ext, w, h = m.group(1), m.group(2).lower(), m.group(3), m.group(4)
        dims = f"{w}×{h} · " if w else ""
        return "image", f"Image · {dims}{ext.upper()} · {size}", ext
    text = preview.strip()
    if URL_RE.match(text):
        return "link", text, None
    return "text", re.sub(r"\s+", " ", text), None


def copy_entry(line: str):
    """Decode and hand to wl-copy, detached so it outlives this process."""
    subprocess.Popen(["sh", "-c", 'printf "%s" "$1" | cliphist decode | wl-copy', "dmon-clip", line],
                     start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


class ClipPopup(Gtk.Window):
    def __init__(self, on_closed):
        super().__init__(title="Dmon Clip")
        self.colors = tokens()
        self.entries = [(line, preview, *describe(preview)) for line, preview in history()]
        self.clear_armed = None

        self.set_decorated(False)
        self.set_app_paintable(True)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.get_style_context().add_class("dmon-clip-window")
        self.load_css()

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "dmon-clip")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.EXCLUSIVE)
        GtkLayerShell.set_exclusive_zone(self, -1)
        for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM,
                     GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
            GtkLayerShell.set_anchor(self, edge, True)
        self.connect("key-press-event", self.key_pressed)
        self.connect("destroy", lambda *_: on_closed())

        overlay = Gtk.Overlay()
        outside = Gtk.EventBox(visible_window=False)
        outside.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        outside.connect("button-press-event", lambda *_: (self.destroy(), True)[1])
        overlay.add(outside)
        self.reveal = Gtk.Revealer(halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER)
        self.reveal.set_transition_type(Gtk.RevealerTransitionType.CROSSFADE)
        self.reveal.set_transition_duration(130 if popup_motion._motion_enabled() else 0)
        overlay.add_overlay(self.reveal)
        self.add(overlay)

    # ----- look -----
    def load_css(self):
        definitions = "".join(f"@define-color {k} {v};\n" for k, v in self.colors.items())
        css = (HERE / "styles.css").read_text().replace('@import url("dmon-colors.css");\n', "")
        provider = Gtk.CssProvider()
        provider.load_from_data((definitions + css).encode())
        Gtk.StyleContext.add_provider_for_screen(self.get_screen(), provider,
                                                 Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)

    def draw_panel(self, widget, cr):
        width, height = widget.get_allocated_width(), widget.get_allocated_height()

        def shade(name, alpha):
            value = self.colors.get(name, "#808080").lstrip("#")
            return (*(int(value[i:i + 2], 16) / 255 for i in (0, 2, 4)), alpha)

        cr.new_sub_path()
        inner = RADIUS - 1
        for x, y, start in ((width - RADIUS, RADIUS, -0.5), (width - RADIUS, height - RADIUS, 0),
                            (RADIUS, height - RADIUS, 0.5), (RADIUS, RADIUS, 1)):
            cr.arc(x, y, inner, start * math.pi, (start + 0.5) * math.pi)
        cr.close_path()
        cr.set_source_rgba(*shade("bg0", 0.95))
        cr.fill_preserve()
        edge = cairo.LinearGradient(0, 0, width, height)
        edge.add_color_stop_rgba(0, *shade("accent", 0.8))
        edge.add_color_stop_rgba(0.5, *shade("border", 0.9))
        edge.add_color_stop_rgba(1, *shade("magenta", 0.65))
        cr.set_source(edge)
        cr.set_line_width(1.5)
        cr.stroke()
        return False

    # ----- build -----
    def show_animated(self):
        display = self.get_display()
        monitor = display.get_monitor_at_window(self.get_window()) if self.get_window() else None
        monitor = monitor or display.get_primary_monitor() or display.get_monitor(0)
        bounds = monitor.get_geometry()
        self.build(min(WIDTH, bounds.width - 32), min(HEIGHT, bounds.height - 96))
        popup_motion._ensure_transparent(self, self.reveal)
        self.show_all()
        self.entry.grab_focus()
        self.reveal.set_reveal_child(True)

    def build(self, width, height):
        panel = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        panel.get_style_context().add_class("clip")
        panel.set_size_request(width, height)
        panel.connect("draw", self.draw_panel)

        head = Gtk.Box(spacing=10)
        title = Gtk.Label(label="Clipboard", xalign=0)
        title.get_style_context().add_class("clip-title")
        self.count = Gtk.Label(xalign=0)
        self.count.get_style_context().add_class("clip-count")
        self.clear_btn = Gtk.Button(label="Clear all")
        self.clear_btn.get_style_context().add_class("clip-clear")
        self.clear_btn.set_can_focus(False)
        self.clear_btn.connect("clicked", lambda *_: self.clear_all())
        head.pack_start(title, False, False, 0)
        head.pack_start(self.count, False, False, 0)
        head.pack_end(self.clear_btn, False, False, 0)
        panel.pack_start(head, False, False, 0)

        bar = Gtk.Box(spacing=10)
        bar.get_style_context().add_class("searchbar")
        icon = Gtk.Image.new_from_icon_name("edit-find-symbolic", Gtk.IconSize.MENU)
        bar.pack_start(icon, False, False, 0)
        self.entry = Gtk.Entry(placeholder_text="Search clipboard…", has_frame=False)
        self.entry.connect("changed", lambda *_: self.refill())
        self.entry.connect("activate", lambda *_: self.copy_selected())
        self.entry.get_accessible().set_name("Search clipboard history")
        bar.pack_start(self.entry, True, True, 0)
        chip = Gtk.Label(label="Super V", valign=Gtk.Align.CENTER)
        chip.get_style_context().add_class("chip")
        bar.pack_end(chip, False, False, 0)
        panel.pack_start(bar, False, False, 0)

        self.stack = Gtk.Stack()
        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.BROWSE)
        self.list.get_style_context().add_class("clip-list")
        self.list.set_activate_on_single_click(True)
        self.list.connect("row-activated", lambda _l, row: self.copy_row(row))
        scroller.add(self.list)
        self.scroller = scroller
        self.empty = Gtk.Label()
        self.empty.get_style_context().add_class("clip-empty")
        self.stack.add_named(scroller, "list")
        self.stack.add_named(self.empty, "empty")
        panel.pack_start(self.stack, True, True, 0)

        hint = Gtk.Label(label="↵ copy    ↑↓ move    Del remove    Esc close", xalign=0)
        hint.get_style_context().add_class("clip-hint")
        panel.pack_start(hint, False, False, 0)
        self.reveal.add(panel)
        self.refill()

    def make_row(self, entry):
        line, preview, kind, text, ext = entry
        row = Gtk.ListBoxRow()
        row.entry = entry
        box = Gtk.Box(spacing=12)
        box.get_style_context().add_class("clip-row")
        if kind == "image":
            frame = Gtk.Box()
            frame.get_style_context().add_class("clip-thumb")
            frame.set_size_request(THUMB_H * 16 // 9, THUMB_H)
            img = Gtk.Image.new_from_icon_name("image-x-generic-symbolic", Gtk.IconSize.DND)
            frame.set_center_widget(img)
            box.pack_start(frame, False, False, 0)
            threading.Thread(target=self.load_thumb, args=(line, ext, img), daemon=True).start()
        else:
            badge = Gtk.Label(label="󰌹" if kind == "link" else "󰅍")
            badge.get_style_context().add_class("clip-badge")
            box.pack_start(badge, False, False, 0)
        label = Gtk.Label(label=text, xalign=0)
        label.set_ellipsize(Pango.EllipsizeMode.END)
        label.set_lines(2 if kind == "text" else 1)
        label.set_line_wrap(kind == "text")
        label.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        label.set_max_width_chars(60)
        label.get_style_context().add_class("clip-text" if kind != "image" else "clip-meta")
        box.pack_start(label, True, True, 0)
        row.add(box)
        return row

    def load_thumb(self, line, ext, img):
        cid = line.split("\t", 1)[0]
        path = THUMBS / f"{cid}.{ext}"
        try:
            THUMBS.mkdir(parents=True, exist_ok=True)
            if not path.exists():
                data = subprocess.run(["cliphist", "decode"], input=line.encode(), capture_output=True,
                                      timeout=5).stdout
                if not data:
                    return
                path.write_bytes(data)
            pix = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(path), THUMB_H * 16 // 9, THUMB_H, True)
        except (OSError, GLib.Error, subprocess.TimeoutExpired):
            return
        GLib.idle_add(lambda: (img.set_from_pixbuf(pix), False)[1])

    def matches(self, query):
        words = query.lower().split()
        for entry in self.entries:
            hay = entry[3].lower() if entry[2] != "image" else f"image picture screenshot {entry[3].lower()}"
            if all(w in hay for w in words):
                yield entry

    def refill(self):
        for child in self.list.get_children():
            child.destroy()
        query = self.entry.get_text().strip()
        found = list(self.matches(query))
        for entry in found[:SHOWN]:
            self.list.add(self.make_row(entry))
        total = len(self.entries)
        self.count.set_text(f"{total} item{'s' if total != 1 else ''}" if not query
                            else f"{len(found)} of {total}")
        self.clear_btn.set_sensitive(total > 0)
        if found:
            self.stack.set_visible_child_name("list")
            self.list.show_all()
            self.list.select_row(self.list.get_row_at_index(0))
        else:
            self.empty.set_text("Nothing copied yet. Copy text or an image and it shows up here."
                                if not total else f"No clipboard items match “{query}”.")
            self.stack.set_visible_child_name("empty")

    # ----- actions -----
    def copy_row(self, row):
        if row is None:
            return
        copy_entry(row.entry[0])
        what = "Image" if row.entry[2] == "image" else "Text"
        subprocess.Popen(["notify-send", "-a", "Clipboard", "-t", "1500", "Copied",
                          f"{what} is on the clipboard. Paste it with Ctrl+V."], start_new_session=True,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.destroy()

    def copy_selected(self):
        self.copy_row(self.list.get_selected_row())

    def delete_selected(self):
        row = self.list.get_selected_row()
        if row is None:
            return
        index = row.get_index()
        subprocess.run(["cliphist", "delete"], input=row.entry[0].encode(), timeout=5, check=False)
        self.entries = [e for e in self.entries if e[0] != row.entry[0]]
        self.refill()
        nxt = self.list.get_row_at_index(min(index, len(self.list.get_children()) - 1))
        if nxt:
            self.list.select_row(nxt)

    def clear_all(self):
        if self.clear_armed is None:
            self.clear_btn.set_label("Click again to clear")
            self.clear_btn.get_style_context().add_class("armed")
            self.clear_armed = GLib.timeout_add_seconds(3, self.disarm)
            return
        GLib.source_remove(self.clear_armed)
        self.clear_armed = None
        subprocess.run(["cliphist", "wipe"], timeout=5, check=False)
        self.entries = []
        self.disarm()
        self.refill()

    def disarm(self):
        self.clear_armed = None
        self.clear_btn.set_label("Clear all")
        self.clear_btn.get_style_context().remove_class("armed")
        return False

    def move(self, step):
        row = self.list.get_selected_row()
        count = len(self.list.get_children())
        if not count:
            return
        index = 0 if row is None else max(0, min(count - 1, row.get_index() + step))
        target = self.list.get_row_at_index(index)
        self.list.select_row(target)
        adj = self.scroller.get_vadjustment()
        alloc = target.get_allocation()
        if alloc.y < adj.get_value():
            adj.set_value(alloc.y)
        elif alloc.y + alloc.height > adj.get_value() + adj.get_page_size():
            adj.set_value(alloc.y + alloc.height - adj.get_page_size())

    def key_pressed(self, _w, event):
        key = event.keyval
        if key == Gdk.KEY_Escape:
            self.destroy()
        elif key == Gdk.KEY_Down:
            self.move(1)
        elif key == Gdk.KEY_Up:
            self.move(-1)
        elif key == Gdk.KEY_Page_Down:
            self.move(6)
        elif key == Gdk.KEY_Page_Up:
            self.move(-6)
        elif key == Gdk.KEY_Delete and not self.entry.get_text():
            self.delete_selected()
        elif key == Gdk.KEY_Delete and event.state & Gdk.ModifierType.SHIFT_MASK:
            self.delete_selected()
        else:
            return False
        return True


def main():
    if existing := warm.active_pid(PID):
        try:
            os.kill(existing, signal.SIGUSR1)
            return
        except ProcessLookupError:
            pass
    with PID.with_suffix(".lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return

        def closed():
            PID.unlink(missing_ok=True)
            warm.finish()

        popup = ClipPopup(closed)

        def close():
            popup.destroy()
            return GLib.SOURCE_REMOVE

        for sig in signal.SIGUSR1, signal.SIGTERM:
            GLibUnix.signal_add(GLib.PRIORITY_HIGH, sig, close)
        try:
            warm.present(popup, PID)
            Gtk.main()
        finally:
            PID.unlink(missing_ok=True)


if __name__ == "__main__":
    warm.serve_or_run(main)
