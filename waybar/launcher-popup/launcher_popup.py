#!/usr/bin/env python3
"""Dmon Launcher ($mod+d): a search bar over a grid of apps, tools and files."""
from __future__ import annotations

import argparse
import fcntl
import math
import os
from pathlib import Path
import signal
import sys

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
gi.require_version("GLibUnix", "2.0")
from gi.repository import Gdk, Gio, GLib, GLibUnix, Gtk, GtkLayerShell, Pango

HERE = Path(__file__).resolve().parent
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
REPO = HERE.parents[1]
DATA = Path(os.environ.get("DMON_DATA") or
            (REPO if (REPO / "branding/themes").is_dir() else
             Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon"))
LIB = DATA / "core/lib" if (DATA / "core/lib/dmon_theme.py").is_file() else DATA / "lib"
sys.path[:0] = [str(HERE.parent / "scripts"), str(HERE.parent / "hub-popup"), str(LIB)]

import bar_anchor
from dmon_theme import tokens
try:
    from dmon_launch import announce, announce_cmd, announce_uri
except ImportError:
    def announce(*_a, **_kw):
        pass
    announce_cmd = announce_uri = announce
from hub_icons import SYMBOLS, symbol
from hub_model import Item, normalized, search
import popup_motion
import popup_warm as warm
try:
    import dmon_account
    import dmon_google
except ImportError:
    dmon_account = dmon_google = None

PID = Path(warm.RUN) / "launcher-popup.pid"
POPUP = str(CONFIG / "sway/waybar/scripts/popup.sh")
SWAY = CONFIG / "sway"
COLUMNS = 5
WIDTH, HEIGHT, RADIUS = 800, 384, 24

SYMBOLS.update({
    "dmon-prompt": "M5 6l6 6-6 6 M13 18h6",
    "dmon-clipboard": "M9 4H7a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V6a2 2 0 0 0-2-2h-2 "
                      "M9 3h6v3H9Z M9 11h6 M9 15h6",
    "dmon-camera": "M5.5 7.5 C7.2 7.5 7.7 7.1 8.3 5.9 C8.8 4.9 9.4 4.5 10.6 4.5 H13.4 "
                   "C14.6 4.5 15.2 4.9 15.7 5.9 C16.3 7.1 16.8 7.5 18.5 7.5 "
                   "C20.3 7.5 21.5 8.7 21.5 10.5 V16.5 C21.5 18.6 20.1 20 18 20 H6 "
                   "C3.9 20 2.5 18.6 2.5 16.5 V10.5 C2.5 8.7 3.7 7.5 5.5 7.5 Z "
                   "M5 5.4c.6-.3 1.3-.3 1.9 0 "
                   "M12 17.75a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z "
                   "M12 15.1a1.35 1.35 0 1 0 0-2.7 1.35 1.35 0 0 0 0 2.7Z M18 10.6h.01",
    "dmon-search": "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14Z M20 20l-4-4",
})

# Tiles that run a command: title, symbol, tone, argv, extra search words.
TOOLS = {
    "@settings": ("Settings", "preferences-system-symbolic", "fg", ["systemsettings"],
                  "preferences display system"),
    "@control": ("Dmon Control", "preferences-desktop-symbolic", "lime", [POPUP, "hub"],
                 "command hub power lock settings"),
    "@studio": ("Dmon Studio", "applications-graphics-symbolic", "violet", [POPUP, "wallpaper"],
                "wallpaper appearance background"),
    "@clip": ("Dmon Clip", "dmon-clipboard", "blue", [POPUP, "clipboard"],
              "clipboard history paste"),
    # The short wait lets the launcher leave the screen before the capture starts.
    "@capture": ("Dmon Capture", "dmon-camera", "blue",
                 ["sh", "-c", 'sleep 0.3; exec "$0" area', str(SWAY / "screenshot.sh")],
                 "screenshot screen grab"),
}
FILE_ROOTS = ("Documents", "Downloads", "Pictures", "Videos", "Music", "Desktop")


def find_files(home, limit=4000):
    """Names under the usual user folders, three levels deep, hidden ones skipped."""
    found = []
    for root in FILE_ROOTS:
        base = home / root
        for directory, folders, names in os.walk(base):
            depth = len(Path(directory).relative_to(base).parts)
            folders[:] = [] if depth >= 2 else [f for f in folders if not f.startswith(".")]
            found += [Path(directory) / name for name in names if not name.startswith(".")]
            if len(found) >= limit:
                return found[:limit]
    return found


def contains(item, query):
    """True when every word appears as typed, not merely as scattered letters."""
    text = normalized(f"{item.title} {item.description} {item.keywords}")
    return all(word in text for word in normalized(query).split())


def rank(apps, files, query, limit=20):
    """Literal app matches, then literal file matches, then loose app matches."""
    found = search(apps, query, len(apps))
    results = [item for item in found if contains(item, query)]
    results += search([item for item in files if contains(item, query)], query, limit)
    results += [item for item in found if not contains(item, query)]
    return results[:limit]


def first_app(apps, *candidates):
    return next((apps[name] for name in candidates if name in apps), None)


class Launcher(Gtk.Window):
    def __init__(self, output_name, on_closed):
        super().__init__(title="Dmon Launcher")
        self.output = bar_anchor.active_output(output_name)
        self.apps = {app.get_id(): app for app in Gio.AppInfo.get_all()
                     if app.get_id() and app.should_show()}
        self.items = {key: Item(key, app.get_display_name(), app.get_description() or "", "",
                                keywords=" ".join(getattr(app, "get_keywords", list)() or ()))
                      for key, app in self.apps.items()}
        self.items.update((key, Item(key, tool[0], "", tool[1], tool[2], tool[4]))
                          for key, tool in TOOLS.items())
        self.files = None
        self.tiles = []
        self.selected = 0
        self.keyboard_used = False
        self.all_apps = False
        self.colors = tokens()
        self.scale = 1

        self.set_decorated(False)
        self.set_app_paintable(True)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.get_style_context().add_class("dmon-launcher-window")
        self.load_css()

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "dmon-launcher")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.EXCLUSIVE)
        GtkLayerShell.set_exclusive_zone(self, -1)
        for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM,
                     GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
            GtkLayerShell.set_anchor(self, edge, True)
        self.connect("key-press-event", self.key_pressed)
        self.connect("destroy", lambda *_: on_closed())

        # A click anywhere outside the panel closes the launcher.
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

    def load_css(self):
        definitions = "".join(f"@define-color {key} {value};\n" for key, value in self.colors.items())
        css = (HERE / "styles.css").read_text().replace('@import url("dmon-colors.css");\n', "")
        provider = Gtk.CssProvider()
        provider.load_from_data((definitions + css).encode())
        Gtk.StyleContext.add_provider_for_screen(
            self.get_screen(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)

    def show_animated(self):
        display = self.get_display()
        monitors = [display.get_monitor(i) for i in range(display.get_n_monitors())]
        rect = (self.output or {}).get("rect", {})
        monitor = next((m for m in monitors if (m.get_geometry().x, m.get_geometry().y)
                        == (rect.get("x"), rect.get("y"))), monitors[0])
        GtkLayerShell.set_monitor(self, monitor)
        self.scale = monitor.get_scale_factor()
        bounds = monitor.get_geometry()
        self.build(min(WIDTH, bounds.width - 32), min(HEIGHT, bounds.height - 64))
        popup_motion._ensure_transparent(self, self.reveal)
        self.show_all()
        self.entry.grab_focus()
        self.reveal.set_reveal_child(True)

    def build(self, width, height):
        panel = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=18)
        panel.get_style_context().add_class("launcher")
        panel.set_size_request(width, height)
        panel.connect("draw", self.draw_panel)

        bar = Gtk.Box(spacing=12)
        bar.get_style_context().add_class("searchbar")
        bar.pack_start(symbol("dmon-search", 20, self.colors, "fg", self.scale), False, False, 0)
        self.entry = Gtk.Entry(placeholder_text="Search apps, files, settings…", has_frame=False)
        self.entry.connect("changed", self.query_changed)
        self.entry.connect("activate", lambda *_: self.activate_selected())
        self.entry.get_accessible().set_name("Search apps, files and settings")
        bar.pack_start(self.entry, True, True, 0)
        chip = Gtk.Label(label="Super D", valign=Gtk.Align.CENTER)
        chip.get_style_context().add_class("chip")
        bar.pack_end(chip, False, False, 0)
        panel.pack_start(bar, False, False, 0)

        self.scroller = Gtk.ScrolledWindow()
        self.scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.grid = Gtk.FlowBox(
            min_children_per_line=COLUMNS, max_children_per_line=COLUMNS, homogeneous=True,
            selection_mode=Gtk.SelectionMode.NONE, row_spacing=14, column_spacing=8,
            valign=Gtk.Align.START)
        self.scroller.add(self.grid)
        panel.pack_start(self.scroller, True, True, 0)
        self.reveal.add(panel)
        self.show_home()

    def draw_panel(self, widget, cr):
        width, height = widget.get_allocated_width(), widget.get_allocated_height()

        def shade(name, alpha):
            value = self.colors[name].lstrip("#")
            return (*(int(value[i:i + 2], 16) / 255 for i in (0, 2, 4)), alpha)

        cr.new_sub_path()
        inner = RADIUS - 1
        for x, y, start in ((width - RADIUS, RADIUS, -0.5), (width - RADIUS, height - RADIUS, 0),
                            (RADIUS, height - RADIUS, 0.5), (RADIUS, RADIUS, 1)):
            cr.arc(x, y, inner, start * math.pi, (start + 0.5) * math.pi)
        cr.close_path()
        cr.set_source_rgba(*shade("bg0", 0.94))
        cr.fill_preserve()
        edge = cairo.LinearGradient(0, 0, width, height)
        edge.add_color_stop_rgba(0, *shade("accent", 0.8))
        edge.add_color_stop_rgba(0.5, *shade("border", 0.9))
        edge.add_color_stop_rgba(1, *shade("magenta", 0.65))
        cr.set_source(edge)
        cr.set_line_width(1.5)
        cr.stroke()
        return False

    # ----- what the grid shows -----
    def home_keys(self):
        files = Gio.AppInfo.get_default_for_type("inode/directory", False)
        web = Gio.AppInfo.get_default_for_uri_scheme("https")
        picks = [
            ("Terminal", "dmon-prompt", "lime", first_app(
                self.apps, "kitty.desktop", "foot.desktop", "Alacritty.desktop")),
            ("Files", "folder-symbolic", "lime", files),
            ("Firefox" if web and "firefox" in (web.get_id() or "").lower() else None, None, "", web),
            ("Code", None, "", first_app(
                self.apps, "code.desktop", "code-oss.desktop", "codium.desktop",
                "cursor.desktop", "dev.zed.Zed.desktop", "nvim.desktop")),
        ]
        keys = []
        for title, name, tone, app in picks:
            if app is None or not app.get_id():
                continue
            key = f"@home-{len(keys)}"
            self.apps[key] = app
            self.items[key] = Item(key, title or app.get_display_name(), "", name or "", tone)
            keys.append(key)
        return keys + list(TOOLS) + ["@more"]

    def show_home(self):
        self.all_apps = False
        keys = self.home_keys()
        self.items["@more"] = Item("@more", "More Apps", "", "view-grid-symbolic")
        self.fill([self.items[key] for key in keys])

    def show_all_apps(self):
        self.all_apps = True
        apps = [item for key, item in self.items.items() if not key.startswith("@")]
        self.fill(sorted(apps, key=lambda item: item.title.casefold()))

    def query_changed(self, entry):
        query = entry.get_text().strip()
        if not query:
            self.show_home()
            return
        if self.files is None:
            self.files = [Item(f"@file:{path}", path.name, "", "")
                          for path in find_files(Path.home())]
        pool = [item for key, item in self.items.items()
                if not key.startswith("@home-") and key != "@more"]
        self.fill(self.google_items(query) + rank(pool, self.files, query))

    def google_items(self, query):
        """Google add-ons in search: 'task: …' and 'event: …' quick add, contacts, Drive files."""
        if dmon_account is None:
            return []
        account = dmon_account.cached()
        if not account:
            return []
        found = []
        lowered = query.lower()
        for prefix, addon, verb in (("task:", "tasks", "Add task"), ("event:", "calendar_write", "Add event")):
            if lowered.startswith(prefix) and dmon_google.granted(account, addon):
                text = query[len(prefix):].strip()
                if text:
                    kind = "gtask" if prefix == "task:" else "gevent"
                    found.append(Item(f"@{kind}:{text}", f"{verb}: {text}", "Google", "dmon-plus", "lime"))
                return found
        if len(query) < 2:
            return found
        if dmon_google.granted(account, "contacts"):
            for person in dmon_google.search_contacts(query, 3):
                detail = ", ".join(person["emails"][:1] + person["phones"][:1])
                found.append(Item(f"@contact:{(person['emails'] or person['phones'] or [''])[0]}",
                                  person["name"], detail, "dmon-person", "blue"))
        if dmon_google.granted(account, "drive"):
            words = lowered.split()
            for item in [f for f in account.get("drive", []) if all(w in f["name"].lower() for w in words)][:3]:
                found.append(Item(f"@drive:{item['link']}", item["name"],
                                  f"Google Drive · {dmon_google.drive_kind(item['mime'])}", "dmon-drive", "blue"))
        return found

    def image_for(self, item):
        if item.icon:
            return symbol(item.icon, 34, self.colors, item.tone, self.scale)
        if item.id.startswith("@file:"):
            kind, _ = Gio.content_type_guess(item.title, None)
            icon = Gio.content_type_get_icon(kind)
        else:
            icon = self.apps[item.id].get_icon()
        theme = Gtk.IconTheme.get_default()
        info = theme.lookup_by_gicon_for_scale(
            icon, 42, self.scale, Gtk.IconLookupFlags.FORCE_SIZE) if icon else None
        if info is None:
            return symbol("view-grid-symbolic", 34, self.colors, "", self.scale)
        try:
            return Gtk.Image.new_from_surface(info.load_surface(None))
        except GLib.Error:
            return symbol("view-grid-symbolic", 34, self.colors, "", self.scale)

    def fill(self, items):
        for child in self.grid.get_children():
            child.destroy()
        self.tiles = []
        self.selected = 0
        self.keyboard_used = False
        for item in items:
            column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=9)
            holder = Gtk.Box(halign=Gtk.Align.CENTER)
            holder.get_style_context().add_class("icon-box")
            holder.set_center_widget(self.image_for(item))
            column.pack_start(holder, False, False, 0)
            name = Gtk.Label(label=item.title, max_width_chars=14,
                             ellipsize=Pango.EllipsizeMode.END)
            name.get_style_context().add_class("tile-label")
            column.pack_start(name, False, False, 0)
            button = Gtk.Button(relief=Gtk.ReliefStyle.NONE, can_focus=False)
            button.get_style_context().add_class("tile")
            button.set_tooltip_text(item.id[6:] if item.id.startswith("@file:") else
                                   f"{item.title}\n{item.description}" if item.description else item.title)
            button.add(column)
            button.connect("clicked", lambda _, chosen=item: self.run(chosen))
            self.grid.add(button)
            self.tiles.append((item, button))
        if not items:
            empty = Gtk.Label(label="Nothing found")
            empty.get_style_context().add_class("empty")
            self.grid.add(empty)
        self.grid.show_all()
        self.scroller.get_vadjustment().set_value(0)
        self.mark()

    # ----- keyboard and launching -----
    def mark(self):
        # On the home grid the highlight appears only once the keyboard is used.
        visible = self.keyboard_used or bool(self.entry.get_text().strip())
        for index, (_, button) in enumerate(self.tiles):
            context = button.get_style_context()
            if visible and index == self.selected:
                context.add_class("selected")
            else:
                context.remove_class("selected")

    def move(self, step):
        if not self.tiles:
            return
        if self.keyboard_used or self.entry.get_text().strip():
            self.selected = max(0, min(len(self.tiles) - 1, self.selected + step))
        self.keyboard_used = True
        self.mark()
        button = self.tiles[self.selected][1]
        position = button.translate_coordinates(self.grid, 0, 0)
        if position:
            self.scroller.get_vadjustment().clamp_page(
                position[1], position[1] + button.get_allocated_height())

    def key_pressed(self, _window, event):
        key = Gdk.keyval_name(event.keyval)
        if key == "Escape":
            if self.entry.get_text():
                self.entry.set_text("")
            elif self.all_apps:
                self.show_home()
            else:
                self.destroy()
            return True
        steps = {"Down": COLUMNS, "Up": -COLUMNS, "Tab": 1, "ISO_Left_Tab": -1}
        if not self.entry.get_text():
            steps.update({"Right": 1, "Left": -1})
        if key in steps:
            self.move(steps[key])
            return True
        return False

    def activate_selected(self):
        if self.tiles:
            self.run(self.tiles[self.selected][0])

    def run_google(self, item):
        kind, _, value = item.id[1:].partition(":")
        if kind == "gtask":
            argv = [_dmon(), "account", "tasks", "add", value]
        elif kind == "gevent":
            argv = [_dmon(), "account", "event", "add", value]
        elif kind == "drive":
            announce_uri(value, item.title)
            Gio.AppInfo.launch_default_for_uri(value, None)
            self.destroy()
            return
        else:  # contact: copy the address
            argv = ["sh", "-c", 'printf "%s" "$1" | wl-copy && notify-send -a Contacts -t 2000 "Copied" "$1"',
                    "dmon", value]
        if kind in ("gtask", "gevent"):
            argv = ["sh", "-c", 'out=$("$@" 2>&1); notify-send -a "Google" -t 3000 "Google" "$out"', "dmon", *argv]
        GLib.spawn_async(argv, flags=GLib.SpawnFlags.SEARCH_PATH)
        self.destroy()

    def run(self, item):
        if item.id == "@more":
            self.show_all_apps()
            return
        if item.id.startswith(("@gtask:", "@gevent:", "@contact:", "@drive:")):
            self.run_google(item)
            return
        try:
            if item.id.startswith("@file:"):
                announce_uri(item.id[6:], item.title)
                Gio.AppInfo.launch_default_for_uri(Path(item.id[6:]).as_uri(), None)
            elif item.id in TOOLS:
                tool_match = {
                    "@settings": ("systemsettings", "preferences-system-symbolic"),
                    "@control": ("dmon-command-hub", "preferences-desktop-symbolic"),
                    "@studio": ("wallpaper", "applications-graphics-symbolic"),
                }.get(item.id)
                if tool_match:
                    announce_cmd(item.title, icon=tool_match[1], match=tool_match[0])
                # Without DO_NOT_REAP_CHILD GLib detaches the child, leaving no zombie.
                GLib.spawn_async(TOOLS[item.id][3], flags=GLib.SpawnFlags.SEARCH_PATH)
            else:
                announce(self.apps[item.id])
                self.apps[item.id].launch([], self.get_display().get_app_launch_context())
        except GLib.Error as error:
            GLib.spawn_async(["notify-send", "-a", "Dmon Launcher", "Dmon Launcher", f"{item.title}: {error.message}"],
                             flags=GLib.SpawnFlags.SEARCH_PATH)
        self.destroy()


def _dmon():
    import shutil
    return shutil.which("dmon") or str(Path.home() / ".local/bin/dmon")


def main():
    parser = argparse.ArgumentParser(description="Toggle Dmon Launcher")
    parser.add_argument("--output", help="Sway output name")
    args = parser.parse_args()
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

        popup = Launcher(args.output, closed)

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
