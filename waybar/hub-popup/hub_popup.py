#!/usr/bin/env python3
"""Dmon Command Hub, a keyboard-first GTK layer-shell menu."""
from __future__ import annotations

import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import signal
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
gi.require_version("GioUnix", "2.0")
gi.require_version("GLibUnix", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GioUnix, GLib, GLibUnix, Gtk, GtkLayerShell, Pango

HERE = Path(__file__).resolve().parent
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
STATE = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
REPO = HERE.parents[1]
DATA = Path(os.environ.get("DMON_DATA") or
            (REPO if (REPO / "branding/themes").is_dir() else
             Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon"))
LIB = DATA / "core/lib" if (DATA / "core/lib/dmon_theme.py").is_file() else DATA / "lib"
sys.path[:0] = [str(HERE.parent / "scripts"), str(LIB)]

import bar_anchor
from dmon_theme import VOID, tokens
from hub_model import Item, Preferences, load_json, search
from hub_icons import SYMBOLS, symbol
import popup_motion
import popup_warm as warm

ICON_COLORS = VOID
ICON_SCALE = 1

PID = Path(warm.RUN) / "hub-popup.pid"
OUTPUT = PID.with_name("dmon-hub-output")
THEME = CONFIG / "dmon/theme"
DMON = shutil.which("dmon") or str(Path.home() / ".local/bin/dmon")
POWER = (
    Item("@lock", "Lock", "Secure this session", "system-lock-screen-symbolic", keywords="screen"),
    Item("@suspend", "Sleep", "Suspend the computer", "weather-clear-night-symbolic", keywords="suspend"),
    Item("@logout", "Logout", "End the Sway session", "system-log-out-symbolic", keywords="sign out exit"),
    Item("@restart", "Restart", "Reboot the computer", "system-reboot-symbolic", keywords="reboot"),
    Item("@shutdown", "Shutdown", "Power off the computer", "system-shutdown-symbolic", "danger", "power off"),
)
QUICK = (
    Item("@settings", "Desktop preferences", "Customize your experience", "preferences-desktop-symbolic", "lime"),
    Item("@themes", "Themes", "Change the desktop palette", "applications-graphics-symbolic", "violet", "appearance"),
    Item("@wallpaper", "Wallpapers", "Choose a desktop background", "image-x-generic-symbolic", "blue", "wallpaper"),
    Item("@shortcuts", "Keyboard shortcuts", "Find your Sway bindings", "input-keyboard-symbolic", "lime", "keybindings"),
    Item("@about", "About Dmon", "Desktop and system information", "dialog-information-symbolic", "lime", "version system information"),
)
INTERNAL = (
    Item("@pins", "Edit pinned applications", "Add, remove or reorder apps", "view-grid-symbolic", "lime", "favorites recent"),
    Item("@monitor", "System monitor", "Open btop", "utilities-system-monitor-symbolic", "mint", "cpu ram memory"),
)


def box(vertical=False, spacing=0, name=None):
    widget = Gtk.Box(orientation=Gtk.Orientation.VERTICAL if vertical else Gtk.Orientation.HORIZONTAL,
                     spacing=spacing)
    if name:
        widget.get_style_context().add_class(name)
    return widget


def label(text, name=None, *, centered=False):
    widget = Gtk.Label(label=text, xalign=0.5 if centered else 0)
    widget.set_ellipsize(Pango.EllipsizeMode.END)
    if name:
        widget.get_style_context().add_class(name)
    return widget


def icon(value, size=18, tone=""):
    if isinstance(value, str) and value in SYMBOLS:
        return symbol(value, size, ICON_COLORS, tone, ICON_SCALE)
    if isinstance(value, Gio.Icon):
        widget = Gtk.Image.new_from_gicon(value, Gtk.IconSize.BUTTON)
    else:
        widget = Gtk.Image.new_from_icon_name(value or "application-x-executable-symbolic", Gtk.IconSize.BUTTON)
    widget.set_pixel_size(size)
    if tone:
        widget.get_style_context().add_class(tone)
    return widget


def button(name, child, callback, *styles):
    widget = Gtk.Button()
    widget.add(child)
    widget.get_accessible().set_name(name)
    for style in styles:
        widget.get_style_context().add_class(style)
    widget.connect("clicked", lambda *_: callback())
    return widget


def refresh_button():
    try:
        Gio.Subprocess.new(["pkill", "-u", str(os.getuid()), "-RTMIN+17", "-x", "waybar"],
                           Gio.SubprocessFlags.STDOUT_SILENCE | Gio.SubprocessFlags.STDERR_SILENCE)
    except GLib.Error:
        pass


def desktop_apps():
    return {app.get_id(): app for app in Gio.AppInfo.get_all()
            if isinstance(app, GioUnix.DesktopAppInfo) and app.get_id() and app.should_show()}


def add_defaults(apps, items):
    """Resolve defaults to actual desktop IDs so pins can be moved like any app."""
    links = (
        ("Terminal", "utilities-terminal-symbolic", "lime", None, ("kitty.desktop", "foot.desktop", "org.gnome.Terminal.desktop")),
        ("Files", "folder-symbolic", "amber", Gio.AppInfo.get_default_for_type("inode/directory", False),
         ("thunar.desktop", "org.gnome.Nautilus.desktop", "org.kde.dolphin.desktop")),
        ("Browser", "web-browser-symbolic", "blue", Gio.AppInfo.get_default_for_uri_scheme("https"),
         ("firefox.desktop", "chromium.desktop", "org.mozilla.firefox.desktop")),
    )
    aliases = {}
    for title, symbol, tone, default, choices in links:
        app_id = next((key for key in ((default.get_id(),) if default else ()) + choices if key in apps), None)
        if app_id:
            aliases[app_id] = Item(app_id, title, items[app_id].title, symbol, tone)
    return aliases


def stylesheet(window):
    global ICON_COLORS
    palette = tokens()
    colors = {key: palette[key] if isinstance(palette[key], str) and
              re.fullmatch(r"#[\dA-Fa-f]{6}", palette[key]) else fallback
              for key, fallback in VOID.items()}
    ICON_COLORS = colors
    definitions = "".join(f"@define-color {key} {color};\n" for key, color in colors.items())
    if load_json(THEME / "tokens.json").get("id", "void") == "void":
        definitions += "@define-color hub_bg #13171C;\n@define-color hub_border #303740;\n"
    else:
        definitions += "@define-color hub_bg mix(@bg1,@surface,0.35);\n@define-color hub_border mix(@border,@faint,0.18);\n"
    provider = Gtk.CssProvider()
    css = (HERE / "styles.css").read_text().removeprefix('@import url("dmon-colors.css");\n')
    provider.load_from_data((definitions + css).encode())
    Gtk.StyleContext.add_provider_for_screen(window.get_screen(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)


def bar_extent(output):
    return next((layer["extent"] for layer in (output or {}).get("layer_shell_surfaces", [])
                 if layer.get("namespace") == "waybar" and layer.get("layer") in {"top", "overlay"}
                 and layer.get("extent")), None)


def configure_layer(window, namespace, keyboard):
    GtkLayerShell.init_for_window(window)
    GtkLayerShell.set_namespace(window, namespace)
    GtkLayerShell.set_layer(window, GtkLayerShell.Layer.OVERLAY)
    GtkLayerShell.set_keyboard_mode(window, keyboard)
    GtkLayerShell.set_exclusive_zone(window, -1)
    for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM, GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
        GtkLayerShell.set_anchor(window, edge, True)


class Hub(Gtk.Window):
    def __init__(self, output_name, on_closed):
        super().__init__(title="Dmon Command Hub")
        self.on_closed = on_closed
        self.output = bar_anchor.active_output(output_name)
        self.monitor = self.find_monitor()
        global ICON_SCALE
        ICON_SCALE = self.monitor.get_scale_factor() if self.monitor else 1
        self.apps = desktop_apps()
        self.items = {
            key: Item(key, app.get_display_name(), app.get_description() or "", "",
                      keywords=" ".join(app.get_keywords() or ()))
            for key, app in self.apps.items()
        }
        self.items.update((item.id, item) for item in QUICK + INTERNAL + POWER)
        self.aliases = add_defaults(self.apps, self.items)
        self.prefs = Preferences(CONFIG / "dmon/hub.json", STATE / "dmon/hub-recent.json",
                                 [*self.aliases, "@settings", "@themes", "@monitor"])
        self.page = "home"
        self.results = []
        self.result_buttons = []
        self.pending = False
        self.dismiss_windows = []
        self.session_label = "Wayland · Sway" if self.output else "Wayland"
        self.version_label = ""
        self.version_number = "Unavailable"
        self.build_version = "Unavailable"
        self.result_page = None
        self.notice = label("", "error")
        self.notice.set_line_wrap(True)
        self.notice.set_no_show_all(True)
        self.motion = popup_motion._motion_enabled()

        self.set_decorated(False)
        self.set_app_paintable(True)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.get_style_context().add_class("dmon-hub-window")
        if not self.motion:
            self.get_style_context().add_class("hub-window-reduced")
        stylesheet(self)
        configure_layer(self, "dmon-command-hub", GtkLayerShell.KeyboardMode.EXCLUSIVE)
        self.connect("key-press-event", self.key_pressed)
        self.connect("destroy", lambda *_: self.on_closed())

        overlay = Gtk.Overlay()
        target = Gtk.EventBox()
        target.set_visible_window(False)
        target.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        target.connect("button-press-event", lambda *_: (self.destroy(), True)[1])
        overlay.add(target)
        self.reveal = Gtk.Revealer(halign=Gtk.Align.START, valign=Gtk.Align.START)
        self.reveal.set_transition_type(Gtk.RevealerTransitionType.SLIDE_DOWN)
        self.reveal.set_transition_duration(180 if self.motion else 0)
        overlay.add_overlay(self.reveal)
        self.add(overlay)

        self.panel = box(True, 14, "hub")
        self.reveal.add(self.panel)
        self.header = box(spacing=11)
        mark = THEME / "panel-mark.svg"
        if not mark.is_file():
            mark = DATA / "assets/brand/svg/dmon-mark-small.svg"
        try:
            image = Gtk.Image.new_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_scale(str(mark), 38, 42, True))
        except GLib.Error:
            image = icon("dmon-symbolic", 38, "lime")
        self.header.pack_start(image, False, False, 0)
        title = box(True)
        title.pack_start(label("dmon", "wordmark"), False, False, 0)
        tagline = label("Own your space.", "secondary")
        tagline.get_style_context().add_class("tagline")
        title.pack_start(tagline, False, False, 0)
        self.header.pack_start(title, True, True, 0)
        close = button("Close Command Hub", icon("window-close-symbolic", 16), self.destroy, "close")
        close.set_valign(Gtk.Align.CENTER)
        self.header.pack_end(close, False, False, 0)

        self.entry = Gtk.Entry(placeholder_text="Search applications, settings and actions…")
        self.entry.get_style_context().add_class("hub-search")
        self.entry.set_icon_from_icon_name(Gtk.EntryIconPosition.PRIMARY, "system-search-symbolic")
        self.entry.set_icon_sensitive(Gtk.EntryIconPosition.SECONDARY, False)
        self.entry.connect("icon-release", lambda _, position, event:
                           self.entry.set_text("") if position == Gtk.EntryIconPosition.SECONDARY else None)
        self.entry.connect("changed", self.search_changed)
        self.entry.connect("activate", lambda *_: self.run_item(self.results[0]) if self.results else None)
        self.entry.get_accessible().set_name("Search Dmon Command Hub")
        self.entry.set_tooltip_text("Press / anywhere in the hub to search")

        self.scroller = Gtk.ScrolledWindow()
        self.scroller.get_style_context().add_class("hub-scroll")
        self.scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroller.set_propagate_natural_height(True)
        self.content = box(True, 12)
        self.scroller.add(self.content)
        self.wrap = box(True, 12)
        self.wrap.set_margin_top(15)
        self.wrap.set_margin_bottom(13)
        self.wrap.set_margin_start(16)
        self.wrap.set_margin_end(16)
        self.wrap.pack_start(self.header, False, False, 0)
        search_line = box(spacing=6)
        search_line.pack_start(self.entry, True, True, 0)
        keycap = button("Focus search", label("/"), self.entry.grab_focus, "keycap")
        search_line.pack_end(keycap, False, False, 0)
        self.wrap.pack_start(search_line, False, False, 0)
        self.wrap.pack_start(self.notice, False, False, 0)
        self.wrap.pack_start(self.scroller, True, True, 0)
        self.actions = self.build_session_controls()
        self.wrap.pack_start(self.actions, False, False, 0)
        self.panel.add(self.wrap)
        self.build_home()

    def metadata(self, argv, callback):
        try:
            proc = Gio.Subprocess.new(argv, Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE)
        except GLib.Error:
            return

        def completed(process, result):
            try:
                _, stdout, _ = process.communicate_utf8_finish(result)
                if stdout and process.get_successful():
                    callback(stdout.strip())
            except (GLib.Error, ValueError):
                pass

        proc.communicate_utf8_async(None, None, completed)

    def read_version(self, output):
        self.version_number = output.removeprefix("dmon ").strip()
        self.version_label.set_text(f"Dmon Desktop {self.version_number}")
        if self.page == "about":
            self.show_about()

    def read_compositor(self, output):
        info = json.loads(output)
        name = "SwayFX" if info.get("sway_original_version") else "Sway"
        self.build_version = f"{name} {info['human_readable']}" if info.get("human_readable") else name
        self.session_label = f"Wayland · {self.build_version}"
        if self.page == "home":
            self.session_info.set_text(self.session_label)
        if self.page == "about":
            self.show_about()

    def find_monitor(self):
        display = self.get_display()
        monitor = None
        rect = self.output["rect"] if self.output else None
        if rect:
            monitor = display.get_monitor_at_point(rect["x"] + rect["width"] // 2,
                                                   rect["y"] + rect["height"] // 2)
        return monitor or display.get_primary_monitor() or display.get_monitor(0)

    def show_animated(self):
        monitor = self.monitor
        if monitor is None:
            raise RuntimeError("Dmon Command Hub requires a connected Wayland output")
        GtkLayerShell.set_monitor(self, monitor)
        bounds = monitor.get_geometry()
        extent = bar_extent(self.output)
        left = extent["x"] if extent else 10
        top = extent["y"] + extent["height"] if extent else 42
        if extent and extent["y"] > bounds.height // 2:
            available = extent["y"] - 12
            self.reveal.set_valign(Gtk.Align.END)
            self.reveal.set_margin_bottom(bounds.height - extent["y"] + 6)
            self.reveal.set_transition_type(Gtk.RevealerTransitionType.SLIDE_UP)
            popup_motion._leave_bar_clickable(self, bounds.height - extent["y"], bottom=True)
        else:
            available = bounds.height - top - 16
            popup_motion._leave_bar_clickable(self, top)
        width = max(1, min(448, bounds.width - 20))
        self.panel.set_size_request(width, -1)
        self.reveal.set_margin_start(max(6, min(left + 4, bounds.width - width - 6)))
        chrome = 220 if bounds.height < 740 else 175
        self.scroller.set_max_content_height(max(48, min(700, available - chrome)))
        popup_motion._ensure_transparent(self, self.reveal)
        self.show_all()
        self.entry.grab_focus()
        panel_top = top + 6 if self.reveal.get_valign() == Gtk.Align.START else 0
        popup_motion._reveal(self.reveal, panel_top, 5, 174)
        self.reveal.set_reveal_child(True)
        self.enable_outside_dismissal()
        self.metadata([DMON, "--version"], self.read_version)
        self.metadata(["swaymsg", "-rt", "get_version"], self.read_compositor)

    def enable_outside_dismissal(self):
        display = self.get_display()
        if display.get_n_monitors() <= 1:
            return
        outputs = {(info["rect"]["x"], info["rect"]["y"]): info for info in bar_anchor._ipc_list(3)
                   if info.get("active") and info.get("rect")}
        for index in range(display.get_n_monitors()):
            monitor = display.get_monitor(index)
            if monitor == self.monitor:
                continue
            overlay = Gtk.Window(decorated=False, app_paintable=True)
            overlay.set_visual(overlay.get_screen().get_rgba_visual())
            overlay.get_style_context().add_class("dmon-hub-window")
            configure_layer(overlay, "dmon-hub-dismiss", GtkLayerShell.KeyboardMode.NONE)
            GtkLayerShell.set_monitor(overlay, monitor)
            overlay.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            overlay.connect("button-press-event", lambda *_: (self.destroy(), True)[1])
            bounds = monitor.get_geometry()
            extent = bar_extent(outputs.get((bounds.x, bounds.y)))
            if extent:
                bottom = extent["y"] > bounds.height // 2
                offset = bounds.height - extent["y"] if bottom else extent["y"] + extent["height"]
                popup_motion._leave_bar_clickable(overlay, offset, bottom)
            popup_motion._ensure_transparent(overlay)
            self.dismiss_windows.append(overlay)
            overlay.show()

    def reset_page(self, page):
        self.page = page
        self.results = []
        self.result_buttons = []
        self.home_buttons = []
        self.notice.hide()
        self.actions.set_visible(page == "home")
        for child in self.content.get_children():
            child.destroy()
        self.scroller.get_vadjustment().set_value(0)

    def add_content(self, widget):
        self.content.pack_start(widget, False, False, 0)
        widget.show_all()
        return widget

    def section(self, title, action=None):
        header = box()
        header.pack_start(label(title, "section-title"), True, True, 0)
        if action:
            header.pack_end(button("Edit pins", icon("view-grid-symbolic", 16, "lime"), action), False, False, 0)
        self.add_content(header)

    def row_content(self, item, app_icon=None, chevron=False):
        content = box(spacing=10)
        glyph = icon(app_icon or item.icon, 18, item.tone)
        glyph.get_style_context().add_class("icon-chip")
        content.pack_start(glyph, False, False, 0)
        titles = box(True, 2)
        titles.pack_start(label(item.title), False, False, 0)
        if item.description:
            titles.pack_start(label(item.description, "secondary"), False, False, 0)
        content.pack_start(titles, True, True, 0)
        if chevron:
            content.pack_end(icon("go-next-symbolic", 14), False, False, 0)
        return content

    def row(self, item, *, app_icon=None, callback=None, chevron=True):
        return button(item.title, self.row_content(item, app_icon, chevron),
                      callback or (lambda: self.run_item(item)))

    def app_icon(self, item):
        return self.apps[item.id].get_icon() if item.id in self.apps and not item.icon else None

    def build_home(self):
        self.reset_page("home")
        self.section("PINNED APPLICATIONS", self.show_pins)
        grid = Gtk.Grid(column_homogeneous=True, column_spacing=8, row_spacing=8)
        pins = [self.aliases.get(key, self.items[key]) for key in self.prefs.pins if key in self.items]
        for index, item in enumerate(pins):
            content = box(True, 6)
            content.pack_start(icon(self.app_icon(item) or item.icon, 22, item.tone), False, False, 0)
            title = {"@settings": "Settings", "@themes": "Appearance"}.get(item.id, item.title)
            content.pack_start(label(title, centered=True), False, False, 0)
            tile = button(item.title, content, lambda selected=item: self.run_item(selected), "pin-tile")
            self.home_buttons.append(tile)
            grid.attach(tile, index % 3, index // 3, 1, 1)
        self.add_content(grid if pins else label("Use Edit pins to add an application.", "secondary"))
        recent = [self.items[key] for key in self.prefs.recent if key in self.apps and key not in self.prefs.pins]
        if self.prefs.show_recent and recent:
            self.section("RECENT APPLICATIONS")
            for item in recent[:3]:
                self.add_content(self.row(item, app_icon=self.app_icon(item), chevron=False))
        self.add_content(Gtk.Separator())
        self.section("QUICK ACCESS")
        links = box(True, 0)
        for item in QUICK:
            links.pack_start(self.row(item), False, False, 0)
        self.add_content(links)
        self.add_content(Gtk.Separator())

        card = box(spacing=10, name="system-card")
        card.pack_start(icon("computer-symbolic", 20, "lime"), False, False, 0)
        text = box(True, 2)
        self.version_label = label("Dmon Desktop" if self.version_number == "Unavailable"
                                   else f"Dmon Desktop {self.version_number}", "heading")
        self.session_info = label(self.session_label, "secondary")
        text.pack_start(self.version_label, False, False, 0)
        text.pack_start(self.session_info, False, False, 0)
        card.pack_start(text, True, True, 0)
        badge = label("Active" if self.output else "Wayland", "badge")
        badge.set_valign(Gtk.Align.CENTER)
        card.pack_end(badge, False, False, 0)
        self.add_content(card)

    def build_session_controls(self):
        actions = box(name="system-actions")
        actions.set_no_show_all(True)
        actions.set_homogeneous(True)
        for item in POWER:
            cell = box(True, 4)
            cell.pack_start(icon(item.icon, 17, item.tone), False, False, 0)
            cell.pack_start(label(item.title, centered=True), False, False, 0)
            actions.pack_start(button(item.title, cell, lambda selected=item: self.run_item(selected), "power"),
                               True, True, 0)
        actions.show_all()
        for child in actions.get_children():
            child.show_all()
        return actions

    def back(self):
        if self.entry.get_text():
            self.search_changed(self.entry)
        else:
            self.build_home()
        self.entry.grab_focus()

    def page_header(self, title):
        row = box(spacing=6)
        back = button("Back", icon("go-previous-symbolic", 17), self.back)
        row.pack_start(back, False, False, 0)
        row.pack_start(label(title, "heading"), True, True, 0)
        self.add_content(row)
        return back

    def show_preferences(self):
        self.reset_page("preferences")
        back = self.page_header("Desktop preferences")
        for item in (*QUICK[1:], INTERNAL[0]):
            self.add_content(self.row(item))
        back.grab_focus()

    def show_about(self):
        self.reset_page("about")
        back = self.page_header("About Dmon")
        host = GLib.get_os_info("PRETTY_NAME") or "Linux"
        output_name = (self.output or {}).get("name", "Unavailable")
        active_theme = load_json(THEME / "tokens.json").get("name", "Dmon Void")
        for title, value in (
            ("Dmon Desktop", self.version_number), ("Compositor", self.build_version),
            ("Session", "Wayland · Active" if self.output else "Wayland"),
            ("Output", output_name), ("Theme", str(active_theme)), ("Host", host),
        ):
            self.add_content(self.row_content(Item("", title, value, "dialog-information-symbolic")))
        back.grab_focus()

    def show_themes(self):
        self.reset_page("themes")
        back = self.page_header("Themes")
        current = load_json(THEME / "tokens.json").get("id")
        for path in sorted((DATA / "branding/themes").glob("*.json")):
            theme = load_json(path)
            theme_id = path.stem
            selection = " · Active" if current == theme_id else ""
            details = str(theme.get("description", "")) + selection
            self.add_content(self.row(Item("", str(theme.get("name", theme_id)), details,
                                   "object-select-symbolic" if selection else "applications-graphics-symbolic",
                                   "lime" if selection else "violet"),
                              callback=lambda selected=theme_id: self.run_checked([DMON, "theme", "set", selected])))
        back.grab_focus()

    def show_pins(self, selected=None):
        self.reset_page("pins")
        back = self.page_header("Pinned applications")
        self.add_content(label("Search for an app and use its star to pin it.", "secondary"))
        pins = self.prefs.pins
        target = back
        for index, key in enumerate(pins):
            row = box(spacing=4)
            title = self.aliases.get(key) or self.items.get(key)
            row.pack_start(label(title.title if title else key), True, True, 4)
            up = button("Move up", icon("go-up-symbolic", 14), lambda i=index: self.move_pin(i, -1))
            down = button("Move down", icon("go-down-symbolic", 14), lambda i=index: self.move_pin(i, 1))
            remove = button("Remove pin", icon("list-remove-symbolic", 14), lambda i=index: self.move_pin(i, 0))
            up.set_sensitive(index > 0)
            down.set_sensitive(index + 1 < len(pins))
            for action in (up, down, remove):
                action.get_accessible().set_description(title.title if title else key)
                row.pack_start(action, False, False, 0)
            if selected and selected[0] == index:
                target = {1: down, -1: up}.get(selected[1], up)
                if not target.get_sensitive():
                    target = remove
            self.add_content(row)
        recent = box()
        recent.pack_start(label("Show recent applications"), True, True, 4)
        toggle = Gtk.Switch(active=self.prefs.show_recent, valign=Gtk.Align.CENTER)
        toggle.get_accessible().set_name("Show recent applications")
        toggle.connect("state-set", self.toggle_recent)
        recent.pack_end(toggle, False, False, 4)
        self.add_content(recent)
        target.grab_focus()

    def toggle_recent(self, switch, enabled):
        try:
            self.prefs.save(show_recent=enabled)
        except OSError as exc:
            self.error(str(exc))
            return True
        return False

    def move_pin(self, index, step):
        pins = list(self.prefs.pins)
        if step:
            pins[index], pins[index + step] = pins[index + step], pins[index]
        else:
            pins.pop(index)
        try:
            self.prefs.save(pins=pins)
        except OSError as exc:
            self.error(str(exc))
            return
        self.show_pins((index + step, step))

    def search_changed(self, entry):
        query = entry.get_text().strip()
        entry.set_icon_from_icon_name(Gtk.EntryIconPosition.SECONDARY,
                                      "edit-clear-symbolic" if query else None)
        entry.set_icon_sensitive(Gtk.EntryIconPosition.SECONDARY, bool(query))
        if not query:
            self.build_home()
            return
        self.reset_page("search")
        self.results = search(self.items.values(), query)
        self.section("SEARCH RESULTS")
        for item in self.results:
            row = box(spacing=4)
            result = self.row(item, app_icon=self.app_icon(item), chevron=False)
            self.result_buttons.append(result)
            row.pack_start(result, True, True, 0)
            if item.id in self.apps or item.id in {"@settings", "@themes", "@monitor"}:
                pinned = item.id in self.prefs.pins
                title = ("Unpin " if pinned else "Pin ") + item.title
                star = button(title, icon("starred-symbolic" if pinned else "non-starred-symbolic",
                                          16, "lime" if pinned else ""),
                              lambda key=item.id: self.toggle_pin(key))
                star.set_tooltip_text(title)
                row.pack_end(star, False, False, 0)
            self.add_content(row)
        if not self.results:
            self.add_content(label("No matches. Try another app or action.", "secondary"))

    def toggle_pin(self, key):
        pins = list(self.prefs.pins)
        if key in pins:
            pins.remove(key)
        else:
            pins.append(key)
        try:
            self.prefs.save(pins=pins)
        except OSError as exc:
            self.error(str(exc))
            return
        self.search_changed(self.entry)
        self.entry.grab_focus()

    def key_pressed(self, _window, event):
        key = event.keyval
        if key == Gdk.KEY_Escape:
            if self.page in {"confirm", "pins", "themes", "about", "preferences"}:
                self.back()
            else:
                self.destroy()
            return True
        if key == Gdk.KEY_slash and (self.get_focus() is not self.entry or not self.entry.get_text()):
            self.entry.grab_focus()
            return True
        if key in (Gdk.KEY_Return, Gdk.KEY_KP_Enter) and self.get_focus() is self.entry and self.results:
            self.run_item(self.results[0])
            return True
        if key == Gdk.KEY_Down and self.get_focus() is self.entry and self.home_buttons:
            self.home_buttons[0].grab_focus()
            return True
        if self.result_buttons and key in (Gdk.KEY_Down, Gdk.KEY_Up):
            focused = self.get_focus()
            if focused is self.entry or focused in self.result_buttons:
                index = self.result_buttons.index(focused) if focused in self.result_buttons else -1
                if key == Gdk.KEY_Down:
                    self.result_buttons[min(index + 1, len(self.result_buttons) - 1)].grab_focus()
                elif index > 0:
                    self.result_buttons[index - 1].grab_focus()
                else:
                    self.entry.grab_focus()
                return True
        return False

    def run_item(self, item):
        if self.pending:
            return
        key = item.id
        if key in self.apps:
            try:
                self.apps[key].launch([], self.get_display().get_app_launch_context())
            except GLib.Error as exc:
                self.error(str(exc))
                return
            try:
                self.prefs.remember(key)
            except OSError as exc:
                print(f"Dmon Command Hub: {exc}", file=sys.stderr)
            self.destroy()
            return
        view = {"@settings": self.show_preferences, "@pins": self.show_pins,
                "@themes": self.show_themes, "@about": self.show_about}
        if key in view:
            view[key]()
            return
        if key in {"@restart", "@shutdown"} and self.prefs.confirm_power:
            self.confirm(item)
            return
        if key == "@wallpaper":
            self.run_external([DMON, "wallpaper", "pick"])
        elif key == "@shortcuts":
            self.run_external([str(CONFIG / "sway/show_keybindings.sh")])
        elif key == "@monitor":
            terminal = next((app for app in ("kitty", "foot") if shutil.which(app)), None)
            if terminal and shutil.which("btop"):
                self.run_external([terminal, "--title", "btop", "-e", "btop"])
            else:
                self.error("System monitor needs btop and a supported terminal.")
        else:
            self.power(key)

    def confirm(self, item):
        self.reset_page("confirm")
        self.add_content(label(f"{item.title} this computer?", "heading"))
        self.add_content(label("Save your work before continuing.", "secondary"))
        row = box(spacing=8)
        cancel = button("Cancel", label("Cancel"), self.back)
        accept = button(item.title, label(item.title), lambda: self.power(item.id), "danger")
        row.pack_end(accept, False, False, 0)
        row.pack_end(cancel, False, False, 0)
        self.add_content(row)
        cancel.grab_focus()

    def power(self, key):
        command = {
            "@lock": [DMON, "lock"], "@suspend": ["systemctl", "suspend"],
            "@logout": ["swaymsg", "exit"], "@restart": ["systemctl", "reboot"],
            "@shutdown": ["systemctl", "poweroff"],
        }.get(key)
        if command:
            self.run_checked(command)

    def run_external(self, argv):
        try:
            Gio.Subprocess.new(argv, Gio.SubprocessFlags.NONE)
        except GLib.Error as exc:
            self.error(str(exc))
        else:
            self.destroy()

    def run_checked(self, argv):
        if self.pending:
            return
        try:
            proc = Gio.Subprocess.new(argv, Gio.SubprocessFlags.STDERR_PIPE | Gio.SubprocessFlags.STDOUT_SILENCE)
        except GLib.Error as exc:
            self.error(str(exc))
            return
        self.pending = True

        def completed(process, result):
            self.pending = False
            try:
                _, _, err = process.communicate_utf8_finish(result)
                if process.get_successful():
                    self.destroy()
                else:
                    self.error(err.strip() if err and err.strip() else "The system declined this action.")
            except GLib.Error as exc:
                self.error(str(exc))

        proc.communicate_utf8_async(None, None, completed)

    def error(self, message):
        self.notice.set_text(message[:220])
        self.notice.show()


def main():
    parser = argparse.ArgumentParser(description="Toggle Dmon Command Hub")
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
        if not GtkLayerShell.is_supported():
            raise SystemExit("Dmon Command Hub needs a Wayland compositor with layer-shell support")

        def closed():
            PID.unlink(missing_ok=True)
            OUTPUT.unlink(missing_ok=True)
            refresh_button()
            warm.finish()

        popup = Hub(args.output, closed)

        def close():
            popup.destroy()
            return GLib.SOURCE_REMOVE

        for sig in signal.SIGUSR1, signal.SIGTERM:
            GLibUnix.signal_add(GLib.PRIORITY_HIGH, sig, close)
        OUTPUT.write_text((popup.output or {}).get("name", ""), encoding="utf-8")
        try:
            warm.present(popup, PID)
            refresh_button()
            Gtk.main()
        finally:
            PID.unlink(missing_ok=True)
            OUTPUT.unlink(missing_ok=True)
    if os.environ.get("GRAPHITE_WARM") == "1":
        warm.finish()


if __name__ == "__main__":
    warm.serve_or_run(main)
