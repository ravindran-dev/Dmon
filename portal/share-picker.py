#!/usr/bin/env python3
"""Dmon screen-share picker for xdg-desktop-portal-wlr (chooser_type=dmenu).

The portal writes one source per line on stdin ("Monitor: ... (eDP-1)" or
"Window: <title> (<32-hex toplevel id>)") and reads the chosen line back from
stdout; printing nothing cancels. The Window tab shows app icons and the
Entire screen tab can show live monitor thumbnails.
"""

import json
import os
import re
import signal
import subprocess
import sys
import threading
from pathlib import Path

import warnings

import gi

warnings.filterwarnings("ignore", category=DeprecationWarning)

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk  # noqa: E402

try:
    gi.require_version("GtkLayerShell", "0.1")
    from gi.repository import GtkLayerShell  # noqa: E402
except (ValueError, ImportError):
    GtkLayerShell = None

THUMB_W, THUMB_H = 240, 135
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")

CSS = """
window.dmon-share { background-color: alpha(@bg0, 0.55); }
.dmon-share * { font-family: "JetBrainsMono Nerd Font", monospace; font-size: 13px; color: @fg; }
.share-panel {
  background-color: alpha(@bg1, 0.97);
  border: 1.5px solid alpha(@accent, 0.72);
  border-radius: 16px;
  box-shadow: 0 16px 40px alpha(@shadow, 0.55);
  padding: 20px 22px 18px 22px;
}
.share-title { font-size: 16px; font-weight: bold; }
.share-sub { color: @fg2; }
.share-tabs { border-bottom: 1px solid @border; }
.share-tab {
  background: none; border: none; box-shadow: none; border-radius: 0;
  padding: 8px 18px; color: @fg2; border-bottom: 2px solid transparent;
}
.share-tab:hover { color: @fg; }
.share-tab.active { color: @accent; border-bottom: 2px solid @accent; }
.share-grid { background: transparent; }
flowboxchild { padding: 0; border-radius: 12px; outline: none; }
.share-card {
  background-color: alpha(@surface, 0.9);
  border: 2px solid transparent;
  border-radius: 12px;
  padding: 8px;
}
flowboxchild:hover .share-card { background-color: alpha(@elevated, 0.95); }
flowboxchild:selected .share-card { border-color: @accent; background-color: alpha(@elevated, 1); }
flowboxchild:selected { background: transparent; }
.share-thumb { background-color: @bg0; border-radius: 8px; }
.share-name { color: @fg; }
.share-empty { color: @fg2; padding: 40px; }
.share-hint { color: @fg2; font-size: 11px; }
button.share-btn {
  background-image: none; box-shadow: none; text-shadow: none;
  border-radius: 10px; padding: 7px 20px; border: 1px solid @border;
  background-color: @surface;
}
button.share-btn:hover { background-color: @elevated; }
button.share-primary { background-color: @accent; border-color: @accent; }
button.share-primary label { color: @on_accent; font-weight: bold; }
button.share-primary:hover { background-color: @accent_hover; }
button.share-primary:disabled { opacity: 0.45; }
scrolledwindow, viewport, undershoot, overshoot { background: transparent; border: none; }
"""

FALLBACK_COLORS = """
@define-color bg0 #090B0E; @define-color bg1 #11151A; @define-color surface #181D24;
@define-color elevated #222831; @define-color border #303740; @define-color fg #F4F6F8;
@define-color fg2 #A4ADB8; @define-color accent #B8F53D; @define-color accent_hover #C8FF5A;
@define-color on_accent #0B1003; @define-color shadow #000000;
"""


def theme_colors() -> str:
    for f in (CONFIG / "dmon/theme/colors.css", CONFIG / "sway/waybar/dmon-colors.css"):
        try:
            return f.read_text()
        except OSError:
            continue
    return FALLBACK_COLORS


def sway_windows() -> dict:
    """foreign-toplevel identifier -> sway window node (title, app_id)."""
    env = dict(os.environ)
    if not env.get("SWAYSOCK"):
        socks = sorted(Path(f"/run/user/{os.getuid()}").glob("sway-ipc.*.sock"))
        if socks:
            env["SWAYSOCK"] = str(socks[-1])
    try:
        tree = json.loads(subprocess.run(["swaymsg", "-t", "get_tree"], env=env, capture_output=True,
                                         text=True, timeout=2).stdout)
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return {}
    found = {}

    def walk(n):
        ident = n.get("foreign_toplevel_identifier")
        if ident:
            found[ident] = n
        for key in ("nodes", "floating_nodes"):
            for c in n.get(key, []):
                walk(c)
    walk(tree)
    return found


class Source:
    def __init__(self, index: int, line: str, windows: dict):
        self.index, self.line = index, line
        self.icon = "video-display-symbolic"
        if line.startswith("Window: "):
            self.kind = "window"
            m = re.match(r"^Window: (.*) \(([0-9a-f]{32})\)$", line)
            self.title, self.target = (m.group(1), m.group(2)) if m else (line[8:], "")
            node = windows.get(self.target, {})
            self.app_id = node.get("app_id") or (node.get("window_properties") or {}).get("class") or ""
            self.icon = app_icon(self.app_id)
            self.label = self.title or self.app_id or "Window"
        else:
            self.kind = "screen"
            m = re.search(r"\(([^()]+)\)\s*$", line)
            self.target = m.group(1) if m else ""
            self.label = re.sub(r"^Monitor:\s*", "", line)
            self.label = re.sub(r"\s*\([^()]+\)\s*$", "", self.label) or self.target

    def capture(self) -> bytes | None:
        # Keep window selection independent of grim's toplevel capture,
        # which can crash on SwayFX when capturing a window thumbnail.
        if self.kind != "screen" or not self.target:
            return None
        try:
            r = subprocess.run(["grim", "-s", "0.3", "-l", "1", "-o", self.target, "-"],
                               capture_output=True, timeout=4)
        except (OSError, subprocess.TimeoutExpired):
            return None
        return r.stdout if r.returncode == 0 and r.stdout else None


def app_icon(app_id: str) -> str:
    if not app_id:
        return "application-x-executable-symbolic"
    for name in (app_id, app_id.lower(), app_id.split(".")[-1].lower()):
        info = Gio.DesktopAppInfo.new(f"{name}.desktop") if name else None
        if info and info.get_icon():
            return info.get_icon().to_string()
    theme = Gtk.IconTheme.get_default()
    for name in (app_id, app_id.lower()):
        if theme.has_icon(name):
            return name
    return "application-x-executable-symbolic"


class Picker(Gtk.Window):
    def __init__(self, sources: list[Source]):
        super().__init__(title="Share your screen")
        self.sources, self.result = sources, None
        self.share, self.current = None, "window"
        self.get_style_context().add_class("dmon-share")
        screen = Gdk.Screen.get_default()
        visual = screen.get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.set_app_paintable(True)
        provider = Gtk.CssProvider()
        provider.load_from_data((theme_colors() + CSS).encode())
        Gtk.StyleContext.add_provider_for_screen(screen, provider, Gtk.STYLE_PROVIDER_PRIORITY_USER)

        if GtkLayerShell and GtkLayerShell.is_supported():
            GtkLayerShell.init_for_window(self)
            GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
            GtkLayerShell.set_namespace(self, "dmon-share-picker")
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.EXCLUSIVE)
            for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM,
                         GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
                GtkLayerShell.set_anchor(self, edge, True)
        else:
            self.set_default_size(860, 600)

        # click outside the panel cancels
        catcher = Gtk.EventBox()
        catcher.connect("button-press-event", self.on_backdrop)
        self.add(catcher)
        panel = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        panel.get_style_context().add_class("share-panel")
        panel.set_halign(Gtk.Align.CENTER)
        panel.set_valign(Gtk.Align.CENTER)
        panel.set_size_request(820, -1)
        self.panel = panel
        catcher.add(panel)

        title = Gtk.Label(label="Choose what to share", xalign=0)
        title.get_style_context().add_class("share-title")
        sub = Gtk.Label(label="The app will be able to see the contents of what you pick.", xalign=0)
        sub.get_style_context().add_class("share-sub")
        panel.pack_start(title, False, False, 0)
        panel.pack_start(sub, False, False, 0)

        tabs = Gtk.Box(spacing=0)
        tabs.get_style_context().add_class("share-tabs")
        panel.pack_start(tabs, False, False, 0)
        self.stack = Gtk.Stack(transition_type=Gtk.StackTransitionType.CROSSFADE, transition_duration=120)
        panel.pack_start(self.stack, True, True, 0)

        self.tab_buttons, self.grids, self.thumbs = {}, {}, {}
        windows = [s for s in sources if s.kind == "window"]
        screens = [s for s in sources if s.kind == "screen"]
        for key, label, items in (("window", "Window", windows), ("screen", "Entire screen", screens)):
            btn = Gtk.Button(label=label)
            btn.get_style_context().add_class("share-tab")
            btn.connect("clicked", lambda _b, k=key: self.show_tab(k))
            tabs.pack_start(btn, True, True, 0)
            self.tab_buttons[key] = btn
            self.stack.add_named(self.build_grid(key, items), key)

        hint = Gtk.Label(label="↵ share   Tab switch   Esc cancel", xalign=0)
        hint.get_style_context().add_class("share-hint")
        cancel = Gtk.Button(label="Cancel")
        cancel.get_style_context().add_class("share-btn")
        cancel.connect("clicked", lambda *_: self.finish(None))
        self.share = Gtk.Button(label="Share")
        for c in ("share-btn", "share-primary"):
            self.share.get_style_context().add_class(c)
        self.share.connect("clicked", lambda *_: self.finish(self.selected()))
        actions = Gtk.Box(spacing=10)
        actions.pack_start(hint, True, True, 0)
        actions.pack_end(self.share, False, False, 0)
        actions.pack_end(cancel, False, False, 0)
        panel.pack_start(actions, False, False, 0)

        self.connect("key-press-event", self.on_key)
        self.connect("delete-event", lambda *_: self.finish(None))
        self.show_all()
        self.show_tab("window" if windows else "screen")
        threading.Thread(target=self.load_thumbs, daemon=True).start()

    def build_grid(self, key: str, items: list[Source]) -> Gtk.Widget:
        if not items:
            empty = Gtk.Label(label="Nothing to share here." if key == "screen"
                              else "No windows can be shared right now.")
            empty.get_style_context().add_class("share-empty")
            return empty
        grid = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.SINGLE, homogeneous=True,
                           min_children_per_line=3, max_children_per_line=3,
                           column_spacing=12, row_spacing=12, activate_on_single_click=False)
        grid.get_style_context().add_class("share-grid")
        grid.connect("child-activated", lambda *_: self.finish(self.selected()))
        grid.connect("selected-children-changed", lambda *_: self.update_share())
        for src in items:
            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
            card.get_style_context().add_class("share-card")
            frame = Gtk.Box()
            frame.get_style_context().add_class("share-thumb")
            frame.set_size_request(THUMB_W, THUMB_H)
            img = Gtk.Image.new_from_icon_name(src.icon, Gtk.IconSize.DIALOG)
            img.set_pixel_size(48)
            frame.set_center_widget(img)
            self.thumbs[src.index] = (frame, img)
            card.pack_start(frame, False, False, 0)
            row = Gtk.Box(spacing=8)
            icon = Gtk.Image.new_from_icon_name(src.icon, Gtk.IconSize.MENU)
            icon.set_pixel_size(16)
            name = Gtk.Label(label=src.label, xalign=0)
            name.set_ellipsize(3)  # Pango.EllipsizeMode.END
            name.set_max_width_chars(26)
            name.get_style_context().add_class("share-name")
            name.set_tooltip_text(src.label)
            row.pack_start(icon, False, False, 0)
            row.pack_start(name, True, True, 0)
            card.pack_start(row, False, False, 0)
            child = Gtk.FlowBoxChild()
            child.add(card)
            child.source = src
            grid.add(child)
        first = grid.get_child_at_index(0)
        if first:
            grid.select_child(first)
        self.grids[key] = grid
        scroll = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER)
        scroll.set_min_content_height(min(2, (len(items) + 2) // 3) * (THUMB_H + 70))
        scroll.set_max_content_height(2 * (THUMB_H + 70))
        scroll.set_propagate_natural_height(True)
        scroll.add(grid)
        return scroll

    def show_tab(self, key: str):
        self.current = key
        self.stack.set_visible_child_name(key)
        for k, b in self.tab_buttons.items():
            ctx = b.get_style_context()
            (ctx.add_class if k == key else ctx.remove_class)("active")
        grid = self.grids.get(key)
        if grid:
            sel = grid.get_selected_children() or [grid.get_child_at_index(0)]
            if sel[0]:
                sel[0].grab_focus()
        self.update_share()

    def selected(self) -> Source | None:
        grid = self.grids.get(self.current)
        sel = grid.get_selected_children() if grid else []
        return sel[0].source if sel else None

    def update_share(self):
        if self.share is not None:
            self.share.set_sensitive(self.selected() is not None)

    def load_thumbs(self):
        for src in self.sources:
            data = src.capture()
            if data:
                GLib.idle_add(self.set_thumb, src.index, data)

    def set_thumb(self, index: int, data: bytes | None):
        if not data or index not in self.thumbs:
            return False
        try:
            loader = GdkPixbuf.PixbufLoader()
            loader.write(data)
            loader.close()
            pix = loader.get_pixbuf()
        except GLib.Error:
            return False
        scale = min(THUMB_W / pix.get_width(), THUMB_H / pix.get_height())
        pix = pix.scale_simple(max(1, int(pix.get_width() * scale)), max(1, int(pix.get_height() * scale)),
                               GdkPixbuf.InterpType.BILINEAR)
        frame, img = self.thumbs[index]
        img.set_from_pixbuf(pix)
        return False

    def on_backdrop(self, _w, event):
        alloc = self.panel.get_allocation()
        inside = alloc.x <= event.x <= alloc.x + alloc.width and alloc.y <= event.y <= alloc.y + alloc.height
        if not inside:
            self.finish(None)
        return False

    def on_key(self, _w, event):
        key = event.keyval
        if key == Gdk.KEY_Escape:
            self.finish(None)
        elif key in (Gdk.KEY_Return, Gdk.KEY_KP_Enter):
            self.finish(self.selected())
        elif key in (Gdk.KEY_Tab, Gdk.KEY_ISO_Left_Tab):
            self.show_tab("screen" if self.current == "window" else "window")
        else:
            return False
        return True

    def finish(self, src: Source | None):
        self.result = src
        Gtk.main_quit()
        return True


def main() -> int:
    lines = [line for line in sys.stdin.read().split("\n") if line]
    if not lines:
        return 0
    if os.environ.get("DMON_SHARE_PICKER_TEST") == "list":
        print("\n".join(lines))
        return 0
    windows = sway_windows()
    sources = [Source(i, line, windows) for i, line in enumerate(lines)]
    try:
        picker = Picker(sources)
    except Exception as e:  # never leave the portal hanging on a UI failure
        print(f"dmon-share-picker: {e}", file=sys.stderr)
        return 1
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, sig, lambda *_: picker.finish(None) or False)
    Gtk.main()
    if picker.result is not None:
        print(picker.result.line, flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
