#!/usr/bin/env python3
"""Dmon Command Hub, a centered glassmorphic GTK layer-shell launcher."""
from __future__ import annotations

import argparse
import concurrent.futures
import datetime as dt
import fcntl
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import sys
import threading
import time
import tomllib
import urllib.request

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
gi.require_version("GioUnix", "2.0")
gi.require_version("GLibUnix", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GioUnix, GLib, GLibUnix, Gtk, GtkLayerShell, Pango

HERE = Path(__file__).resolve().parent
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
STATE = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
REPO = HERE.parents[1]
DATA = Path(os.environ.get("DMON_DATA") or
            (REPO if (REPO / "branding/themes").is_dir() else
             Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon"))
LIB = DATA / "core/lib" if (DATA / "core/lib/dmon_theme.py").is_file() else DATA / "lib"
sys.path[:0] = [str(HERE.parent / "scripts"), str(LIB)]

import bar_anchor
import dmon_account
import dmon_google
from dmon_theme import VOID
try:
    from dmon_launch import announce, announce_action, announce_cmd, announce_uri
except ImportError:
    def announce(*_a, **_kw):
        pass
    announce_action = announce_cmd = announce_uri = announce
import hub_dashboard as dash
from hub_model import Item, Preferences, load_json, normalized, search
from hub_icons import SYMBOLS, symbol_surface
import popup_motion
import popup_warm as warm

ICON_COLORS = VOID
ICON_SCALE = 1

PID = Path(warm.RUN) / "hub-popup.pid"
OUTPUT = PID.with_name("dmon-hub-output")
THEME = CONFIG / "dmon/theme"
THEME_TOKENS = THEME / "tokens.json"
WALLPAPER_STATE = CONFIG / "sway/graphite/wallpaper.json"
WALLPAPER_FALLBACK = CONFIG / "sway/graphite/wallpaper.png"
HUB_CACHE = CACHE / "dmon-hub"
DMON = shutil.which("dmon") or str(Path.home() / ".local/bin/dmon")

CARD_RADIUS = 28
PANEL = (968, 724)
PIN_COLUMNS = 6
PIN_NAMES = {"kitty.desktop": "Terminal", "thunar.desktop": "Files", "firefox.desktop": "Firefox",
             "nvim.desktop": "Neovim", "@settings": "Settings", "@themes": "Themes",
             "@monitor": "Monitor", "@wallpaper": "Wallpapers",
             "onlyoffice-desktopeditors.desktop": "ONLYOFFICE"}
PIN_SYMBOLS = {"kitty.desktop": ("utilities-terminal-symbolic", "lime"),
               "thunar.desktop": ("folder-symbolic", "lime"),
               "@settings": ("preferences-system-symbolic", "fg")}
SECTIONS = (("home", "Apps", "view-grid-symbolic"), ("recent", "Recent", "dmon-clock"),
            ("files", "Files", "folder-symbolic"), ("system", "System", "dmon-layers"),
            ("workspaces", "Workspaces", "dmon-screen"),
            ("preferences", "Preferences", "preferences-desktop-symbolic"))

POWER = (
    Item("@lock", "Lock", "Secure this session", "system-lock-screen-symbolic", keywords="screen"),
    Item("@suspend", "Sleep", "Suspend the computer", "weather-clear-night-symbolic", keywords="suspend"),
    Item("@logout", "Logout", "Log out of Dmon Desktop", "system-log-out-symbolic", keywords="sign out exit"),
    Item("@restart", "Restart", "Reboot the computer", "system-reboot-symbolic", keywords="reboot"),
    Item("@shutdown", "Shutdown", "Power off the computer", "system-shutdown-symbolic", "danger", "power off"),
)
QUICK = (
    Item("@themes", "Themes", "Change the desktop palette", "applications-graphics-symbolic", "violet", "appearance"),
    Item("@wallpaper", "Wallpapers", "Choose a desktop background", "image-x-generic-symbolic", "blue", "wallpaper"),
    Item("@shortcuts", "Keybindings", "Search every Dmon shortcut", "input-keyboard-symbolic", "lime", "keyboard shortcuts"),
    Item("@account", "Google account", "Calendar, meetings, tasks, mail, YouTube, Drive",
         "dmon-clock", "blue", "gmail sign in calendar events meet tasks contacts youtube drive photos"),
    Item("@about", "About Dmon", "Desktop and system information", "dialog-information-symbolic", "lime", "version system information"),
)
INTERNAL = (
    Item("@settings", "Desktop preferences", "Customize your experience", "preferences-desktop-symbolic", "lime"),
    Item("@pins", "Edit pinned apps", "Add, remove or reorder apps", "view-grid-symbolic", "lime", "favorites recent"),
    Item("@monitor", "System monitor", "Open btop", "utilities-system-monitor-symbolic", "mint", "cpu ram memory"),
    Item("@autolock", "Toggle auto-lock", "Enable or disable automatic screen lock", "changes-prevent-symbolic", "lime", "idle screen lock"),
    Item("@screenshot-sound", "Screenshot sound", "Toggle camera shutter sound", "camera-photo-symbolic", "blue", "capture photo click shutter audio"),
)


def _hex_rgba(hex_str, alpha=1.0):
    h = hex_str.lstrip("#")
    if len(h) != 6:
        return (0.07, 0.09, 0.11, alpha)
    return (int(h[0:2], 16) / 255.0, int(h[2:4], 16) / 255.0, int(h[4:6], 16) / 255.0, alpha)


def _rounded_rect(cr, x, y, w, h, r):
    r = min(r, w / 2.0, h / 2.0)
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi / 2, 0)
    cr.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
    cr.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
    cr.arc(x + r, y + r, r, math.pi, 3 * math.pi / 2)
    cr.close_path()


def _resolve_wallpaper():
    state = load_json(WALLPAPER_STATE)
    for key in ("image", "path"):
        val = state.get(key)
        if isinstance(val, str) and Path(val).is_file():
            return Path(val)
    if WALLPAPER_FALLBACK.is_file():
        return WALLPAPER_FALLBACK
    return None


def _build_blurred_bg(wp, mtime, width, height, scale):
    key = hashlib.sha1(f"{wp}:{mtime}:{width}x{height}@{scale}".encode()).hexdigest()[:16]
    cached = HUB_CACHE / f"bg-{key}.png"
    if cached.is_file():
        try:
            surf = cairo.ImageSurface.create_from_png(str(cached))
            surf.set_device_scale(scale, scale)
            return surf
        except (cairo.Error, OSError):
            pass

    try:
        # Load at modest size first for fast cover-crop + 2-stage optical blur
        pre_w = 320
        pix = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(wp), pre_w, pre_w, True)
        pw, ph = pix.get_width(), pix.get_height()
        target_ratio = width / max(1, height)
        src_ratio = pw / max(1, ph)
        if src_ratio > target_ratio:
            cw = max(1, int(ph * target_ratio))
            cx = max(0, (pw - cw) // 2)
            cropped = pix.new_subpixbuf(cx, 0, cw, ph)
        else:
            ch = max(1, int(pw / target_ratio))
            cy = max(0, (ph - ch) // 2)
            cropped = pix.new_subpixbuf(0, cy, pw, ch)

        # 2-stage bilinear downscale produces a smooth, artifact-free Gaussian-like blur
        s1_w, s1_h = 144, max(24, round(144 * height / max(1, width)))
        s2_w, s2_h = 64, max(16, round(64 * height / max(1, width)))
        stage1 = cropped.scale_simple(s1_w, s1_h, GdkPixbuf.InterpType.BILINEAR)
        stage2 = stage1.scale_simple(s2_w, s2_h, GdkPixbuf.InterpType.BILINEAR)

        pw_out, ph_out = width * scale, height * scale
        surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, pw_out, ph_out)
        cr = cairo.Context(surf)
        cr.scale(pw_out / s2_w, ph_out / s2_h)
        Gdk.cairo_set_source_pixbuf(cr, stage2, 0, 0)
        cr.get_source().set_filter(cairo.FILTER_BILINEAR)
        cr.paint()

        try:
            HUB_CACHE.mkdir(parents=True, exist_ok=True)
            temporary = cached.with_suffix(f".{os.getpid()}.tmp")
            try:
                surf.write_to_png(str(temporary))
                temporary.replace(cached)
            finally:
                temporary.unlink(missing_ok=True)
            for old in HUB_CACHE.glob("bg-*.png"):
                if old != cached:
                    old.unlink(missing_ok=True)
        except OSError:
            pass

        surf.set_device_scale(scale, scale)
        return surf
    except (GLib.Error, OSError, cairo.Error):
        return None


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


def themed_icon(name, size, tone=""):
    widget = Gtk.Image.new_from_surface(symbol_surface(name, size, ICON_COLORS, tone, ICON_SCALE))
    widget.dmon_symbol = (name, size, tone)
    return widget


def refresh_icons(widget, colors):
    spec = getattr(widget, "dmon_symbol", None)
    if spec:
        name, size, tone = spec
        widget.set_from_surface(symbol_surface(name, size, colors, tone, ICON_SCALE))
    elif isinstance(widget, Gtk.Container):
        for child in widget.get_children():
            refresh_icons(child, colors)


def icon(value, size=20, tone=""):
    if isinstance(value, str) and value in SYMBOLS:
        return themed_icon(value, size, tone)
    if isinstance(value, Gio.Icon):
        theme = Gtk.IconTheme.get_default()
        if theme is not None:
            info = theme.lookup_by_gicon_for_scale(value, size, ICON_SCALE, Gtk.IconLookupFlags.FORCE_SIZE)
            if info is not None:
                try:
                    surf = info.load_surface(None)
                    return Gtk.Image.new_from_surface(surf)
                except GLib.Error:
                    pass
        widget = Gtk.Image.new_from_gicon(value, Gtk.IconSize.DND)
    else:
        widget = Gtk.Image.new_from_icon_name(value or "application-x-executable-symbolic", Gtk.IconSize.DND)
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


def photo(path, size):
    """Round profile picture, or None when it cannot be read."""
    try:
        pixels = size * ICON_SCALE
        pixbuf = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(path), pixels, pixels, False)
    except GLib.Error:
        return None
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, pixels, pixels)
    cr = cairo.Context(surface)
    cr.arc(pixels / 2, pixels / 2, pixels / 2, 0, 2 * math.pi)
    cr.clip()
    Gdk.cairo_set_source_pixbuf(cr, pixbuf, 0, 0)
    cr.paint()
    surface.set_device_scale(ICON_SCALE, ICON_SCALE)
    return Gtk.Image.new_from_surface(surface)


THUMBS = dmon_account.CACHE_DIR / "thumbs"
THUMB_POOL = concurrent.futures.ThreadPoolExecutor(4, thread_name_prefix="dmon-thumb")


def rounded_picture(path, width, height, radius):
    """Picture scaled to cover width x height, with rounded corners (cairo surface)."""
    try:
        pixbuf = GdkPixbuf.Pixbuf.new_from_file(str(path))
    except GLib.Error:
        return None
    w, h = width * ICON_SCALE, height * ICON_SCALE
    scale = max(w / pixbuf.get_width(), h / pixbuf.get_height())
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
    cr = cairo.Context(surface)
    r = radius * ICON_SCALE
    cr.new_sub_path()
    for x, y, a in ((w - r, r, -math.pi / 2), (w - r, h - r, 0), (r, h - r, math.pi / 2), (r, r, math.pi)):
        cr.arc(x, y, r, a, a + math.pi / 2)
    cr.close_path()
    cr.clip()
    cr.translate((w - pixbuf.get_width() * scale) / 2, (h - pixbuf.get_height() * scale) / 2)
    cr.scale(scale, scale)
    Gdk.cairo_set_source_pixbuf(cr, pixbuf, 0, 0)
    cr.paint()
    surface.set_device_scale(ICON_SCALE, ICON_SCALE)
    return surface


def color_bar(color, height=36):
    """Slim rounded bar in a calendar's colour (falls back to the text colour)."""
    area = Gtk.DrawingArea()
    area.set_size_request(4, height)
    area.set_valign(Gtk.Align.CENTER)
    rgba = Gdk.RGBA()
    known = bool(color) and rgba.parse(color)

    def draw(widget, cr):
        shade = rgba if known else widget.get_style_context().get_color(Gtk.StateFlags.NORMAL)
        Gdk.cairo_set_source_rgba(cr, shade)
        alloc = widget.get_allocation()
        r = alloc.width / 2
        cr.arc(r, r, r, math.pi, 0)
        cr.arc(r, alloc.height - r, r, 0, math.pi)
        cr.close_path()
        cr.fill()
    area.connect("draw", draw)
    return area


def compact(number):
    number = int(number or 0)
    return f"{number / 1000:.1f}k".replace(".0k", "k") if number >= 1000 else str(number)


def ago(stamp):
    if not stamp:
        return ""
    seconds = time.time() - stamp
    if seconds < 60:
        return "now"
    for size, unit in ((86400 * 7, None), (86400, "d"), (3600, "h"), (60, "m")):
        if seconds >= size:
            if unit is None:
                return time.strftime("%d %b", time.localtime(stamp))
            return f"{int(seconds // size)}{unit} ago"
    return "now"


def iso_ago(text):
    try:
        return ago(dt.datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()) if text else ""
    except ValueError:
        return ""


def due_text(due):
    if not due:
        return ""
    try:
        day = dt.date.fromisoformat(due[:10])
    except ValueError:
        return ""
    delta = (day - dt.date.today()).days
    return ("Overdue" if delta < 0 else "Today" if delta == 0 else "Tomorrow" if delta == 1
            else day.strftime("%a %d %b"))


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
    for title, sym, tone, default, choices in links:
        app_id = next((key for key in ((default.get_id(),) if default else ()) + choices if key in apps), None)
        if app_id:
            aliases[app_id] = Item(app_id, title, items[app_id].title, sym, tone)
    return aliases


def read_palette():
    data = load_json(THEME_TOKENS)
    palette = data.get("colors")
    if not isinstance(palette, dict) or data.get("mode") not in ("light", "dark"):
        return None
    colors = {key: value if isinstance(value := palette.get(key), str)
              and re.fullmatch(r"#[\dA-Fa-f]{6}", value) else fallback
              for key, fallback in VOID.items()}
    return {"id": data.get("id", "void"), "name": data.get("name", "Dmon Void"),
            "mode": data["mode"], "colors": colors}


def stylesheet(window):
    global ICON_COLORS
    palette = window.palette
    colors = ICON_COLORS = palette["colors"]
    settings = window.get_settings()
    settings.set_property("gtk-application-prefer-dark-theme", palette["mode"] == "dark")
    definitions = "".join(f"@define-color {key} {color};\n" for key, color in colors.items())
    if palette["id"] == "void":
        definitions += "@define-color hub_border #303740;\n"
    else:
        definitions += "@define-color hub_border mix(@border,@faint,0.18);\n"
    css = (HERE / "styles.css").read_text().removeprefix('@import url("dmon-colors.css");\n')
    provider = window.theme_provider
    if provider is None:
        provider = window.theme_provider = Gtk.CssProvider()
        provider.load_from_data((definitions + css).encode())
        Gtk.StyleContext.add_provider_for_screen(window.get_screen(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    else:
        provider.load_from_data((definitions + css).encode())


def configure_layer(window, namespace, keyboard):
    GtkLayerShell.init_for_window(window)
    GtkLayerShell.set_namespace(window, namespace)
    GtkLayerShell.set_layer(window, GtkLayerShell.Layer.OVERLAY)
    GtkLayerShell.set_keyboard_mode(window, keyboard)
    GtkLayerShell.set_exclusive_zone(window, -1)
    for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.BOTTOM, GtkLayerShell.Edge.LEFT, GtkLayerShell.Edge.RIGHT):
        GtkLayerShell.set_anchor(window, edge, True)


class Meter(Gtk.DrawingArea):
    """A rounded load bar, drawn here so the user's GTK theme cannot grey it."""

    def __init__(self):
        super().__init__()
        self.fraction = 0.0
        self.set_size_request(-1, 8)
        self.connect("draw", self.paint)

    def set_fraction(self, fraction):
        self.fraction = fraction
        self.queue_draw()

    def paint(self, _widget, cr):
        width, height = self.get_allocated_width(), self.get_allocated_height()
        for share, name in ((1.0, "elevated"), (self.fraction, "accent")):
            if share > 0:
                cr.set_source_rgba(*_hex_rgba(ICON_COLORS[name]))
                _rounded_rect(cr, 0, 0, max(height, width * share), height, height / 2)
                cr.fill()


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
        self.grid_entries = []
        self.selected_index = 0
        self.pending = False
        self._sound_guard = False
        self.dismiss_windows = []
        self.bg_surface = None
        self.wallpaper_key = None
        self.backdrop_loading = False
        self.closed = False
        self.palette = read_palette() or {"id": "void", "name": "Dmon Void", "mode": "dark", "colors": VOID}
        self.theme_provider = None
        self.theme_rows = {}
        self.appearance_monitors = []
        self.appearance_timer = 0
        self.palette_timer = 0
        self.panel_w, self.panel_h = PANEL
        self.columns = 2
        self.files = None
        self.recent_files = []
        self.file_cards = []
        self.meters = {}
        self.cpu_previous = None
        self.meter_timer = 0
        self.session_label = "Dmon Desktop" if self.output else "Wayland"
        self.version_number = "Unavailable"
        self.build_version = "Unavailable"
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
        self.connect("destroy", self.close_hub)

        overlay = Gtk.Overlay()
        target = Gtk.EventBox()
        target.set_visible_window(False)
        target.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        target.connect("button-press-event", lambda *_: (self.destroy(), True)[1])
        overlay.add(target)

        self.reveal = Gtk.Revealer(halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER)
        self.reveal.set_transition_type(Gtk.RevealerTransitionType.CROSSFADE)
        self.reveal.set_transition_duration(140 if self.motion else 0)
        overlay.add_overlay(self.reveal)
        self.add(overlay)

        self.panel = box(True, 0, "hub")
        self.panel.set_app_paintable(True)
        self.panel.connect("draw", self.on_panel_draw)
        self.reveal.add(self.panel)

        frame = box(True, 18, "hub-body")
        self.panel.pack_start(frame, True, True, 0)
        frame.pack_start(self.build_header(), False, False, 0)

        search_row = Gtk.Overlay()
        self.entry = Gtk.Entry(placeholder_text="Search apps, files, settings, commands…")
        self.entry.get_style_context().add_class("hub-search")
        self.entry.set_icon_from_icon_name(Gtk.EntryIconPosition.PRIMARY, "system-search-symbolic")
        self.entry.set_icon_sensitive(Gtk.EntryIconPosition.SECONDARY, False)
        self.entry.connect("icon-release", lambda _, position, event:
                           self.entry.set_text("") if position == Gtk.EntryIconPosition.SECONDARY else None)
        self.entry.connect("changed", self.search_changed)
        self.entry.get_accessible().set_name("Search Dmon Hub")
        search_row.add(self.entry)
        chip = label("Ctrl K", "key-chip")
        chip.set_halign(Gtk.Align.END)
        chip.set_valign(Gtk.Align.CENTER)
        chip.set_margin_end(46)
        search_row.add_overlay(chip)
        search_row.set_overlay_pass_through(chip, True)
        frame.pack_start(search_row, False, False, 0)

        body = box(False, 20)
        body.pack_start(self.build_sidebar(), False, False, 0)
        main_column = box(True, 8)
        main_column.pack_start(self.notice, False, False, 0)
        self.scroller = Gtk.ScrolledWindow()
        self.scroller.get_style_context().add_class("hub-scroll")
        self.scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.content = box(True, 14)
        self.scroller.add(self.content)
        main_column.pack_start(self.scroller, True, True, 0)
        body.pack_start(main_column, True, True, 0)
        frame.pack_start(body, True, True, 0)

        self.build_home()
        self.watch_appearance()

    def build_header(self):
        header = box(False, 18)
        self.logo = Gtk.Image()
        self.load_mark()
        header.pack_start(self.logo, False, False, 6)
        titles = box(True, 2)
        titles.set_valign(Gtk.Align.CENTER)
        titles.pack_start(label("Dmon Hub", "brand"), False, False, 0)
        titles.pack_start(label("Launch · Create · Control", "tagline"), False, False, 0)
        header.pack_start(titles, True, True, 0)
        gear = button("Preferences", icon("preferences-system-symbolic", 22, "fg"),
                      self.show_preferences, "round")
        gear.set_valign(Gtk.Align.CENTER)
        header.pack_end(gear, False, False, 0)
        chip = box(False, 8, "super-chip")
        chip.pack_start(themed_icon("dmon-super", 16, "fg"), False, False, 0)
        chip.pack_start(label("Super"), False, False, 0)
        chip.set_valign(Gtk.Align.CENTER)
        header.pack_end(chip, False, False, 0)
        self.next_event = box()
        self.next_event.set_valign(Gtk.Align.CENTER)
        header.pack_end(self.next_event, False, False, 0)
        return header

    def load_mark(self):
        try:
            master = DATA / "assets/brand/svg/dmon-mark-small.svg"
            colors = self.palette["colors"]
            svg = master.read_text().replace("#F4F6F8", colors["fg"]).replace("#B8F53D", colors["accent"])
            loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
            size = 58 * ICON_SCALE
            loader.set_size(size, size)
            loader.write(svg.encode())
            loader.close()
            self.logo.set_from_surface(Gdk.cairo_surface_create_from_pixbuf(loader.get_pixbuf(), ICON_SCALE, None))
        except (OSError, GLib.Error):
            self.logo.set_from_icon_name("view-grid-symbolic", Gtk.IconSize.DIALOG)

    def watch_appearance(self):
        paths = (THEME_TOKENS, WALLPAPER_STATE, WALLPAPER_FALLBACK)
        for directory in {path.parent for path in paths}:
            try:
                monitor = Gio.File.new_for_path(str(directory)).monitor_directory(
                    Gio.FileMonitorFlags.WATCH_MOVES, None)
            except GLib.Error:
                continue
            monitor.connect("changed", self.appearance_changed)
            self.appearance_monitors.append(monitor)

    def appearance_changed(self, _monitor, file, other_file, _event):
        watched = {str(THEME_TOKENS), str(WALLPAPER_STATE), str(WALLPAPER_FALLBACK)}
        if any(item is not None and item.get_path() in watched for item in (file, other_file)):
            if not self.appearance_timer:
                self.appearance_timer = GLib.timeout_add(35, self.apply_queued_appearance)

    def apply_queued_appearance(self):
        self.appearance_timer = 0
        self.refresh_appearance()
        return GLib.SOURCE_REMOVE

    def close_hub(self, _window):
        self.closed = True
        for timer in (self.appearance_timer, self.palette_timer):
            if timer:
                GLib.source_remove(timer)
        for monitor in self.appearance_monitors:
            monitor.cancel()
        self.stop_meters()
        self.on_closed()

    def build_sidebar(self):
        sidebar = box(True, 6)
        sidebar.set_size_request(188, -1)
        sidebar.set_hexpand(False)  # the account labels must not widen the column
        self.nav = {}
        for mode, title, name in SECTIONS:
            content = box(False, 14)
            glyph = box()
            content.pack_start(glyph, False, False, 0)
            content.pack_start(label(title, "nav-label"), True, True, 0)
            action = {"home": self.go_home, "preferences": self.show_preferences}.get(
                mode, lambda page=mode: self.show_section(page))
            entry = button(title, content, action, "nav")
            self.nav[mode] = (entry, glyph, name)
            sidebar.pack_start(entry, False, False, 0)

        user = box(False, 4, "user-card")
        self.identity = box()
        user.pack_start(self.identity, True, True, 0)
        self.fill_identity()
        power = button("Power and session", icon("system-shutdown-symbolic", 20, "fg"),
                       self.show_power, "round-flat")
        power.set_valign(Gtk.Align.CENTER)
        user.pack_end(power, False, False, 0)
        sidebar.pack_end(user, False, False, 0)
        return sidebar

    def fill_identity(self):
        """User card and next-event chip from the last account sync."""
        account = dmon_account.cached()
        for holder in (self.identity, self.next_event):
            for child in holder.get_children():
                child.destroy()
        name = (account.get("name") or GLib.get_user_name()).split()[0]
        content = box(False, 10)
        picture = account and dmon_account.avatar_path()
        avatar = (picture and photo(picture, 38)) or label(name[:1].upper(), "avatar", centered=True)
        avatar.set_valign(Gtk.Align.CENTER)
        content.pack_start(avatar, False, False, 0)
        names = box(True, 1)
        names.set_valign(Gtk.Align.CENTER)
        unread = (account.get("mail") or {}).get("unread", 0)
        second = account.get("email") or "Dmon Desktop"
        if unread:
            second = f"{unread} unread · {second}"
        for text, style in ((name, "user-name"), (second, "secondary")):
            line = label(text, style)
            line.set_max_width_chars(1)
            line.set_hexpand(True)
            names.pack_start(line, False, False, 0)
        content.pack_start(names, True, True, 0)
        entry = button("Google account", content, self.show_account, "account")
        if account:
            entry.set_tooltip_text(account["email"])
        self.identity.pack_start(entry, True, True, 0)
        entry.show_all()

        meeting = account and dmon_google.joinable(account)
        if meeting:
            text = label(f"Join  {meeting['title']}")
            text.set_max_width_chars(34)
            chip = button("Join meeting", text, lambda link=meeting["meet"]: self.open_link(link), "event-chip")
            self.next_event.pack_start(chip, False, False, 0)
            chip.show_all()
            return
        today = [e for e in dmon_account.upcoming(account, 1)
                 if dmon_account.describe(e).startswith(("Now", "Today", "Tomorrow"))]
        if today:
            text = label(f"{dmon_account.describe(today[0])}  {today[0]['title']}")
            text.set_max_width_chars(34)
            chip = button("Next event", text, self.show_account, "event-chip")
            self.next_event.pack_start(chip, False, False, 0)
            chip.show_all()

    def sync_account(self, force=False):
        """Refresh the account in the background; the hub never waits on it."""
        data = dmon_account.cached()
        if not data or not (force or dmon_account.is_stale(data)):
            return

        def refreshed(_output):
            self.fill_identity()
            if self.page == "account":
                self.show_account()

        self.metadata([DMON, "account", "sync"], refreshed)

    # ------------------------------------------------------------ Google account page
    ACCOUNT_TABS = (("overview", "Overview", None), ("youtube", "YouTube", "youtube"), ("mail", "Mail", "gmail"),
                    ("drive", "Drive", "drive"), ("settings", "Settings", None))

    def show_account(self, tab=None):
        if tab:
            self.account_tab = tab
        tab = getattr(self, "account_tab", "overview")
        self.reset_page("account")
        self.account_gen = getattr(self, "account_gen", 0) + 1
        back = self.page_header("Google account")
        account = dmon_account.cached()
        if not account:
            hero = box(True, 10, "acct-card")
            hero.pack_start(label("Bring Google to your desktop", "acct-name"), False, False, 0)
            for line in ("Calendar and one-click meeting joins, Tasks, Gmail (sender and subject only),",
                         "YouTube from your subscriptions, Drive, Contacts and Photos wallpapers."):
                hero.pack_start(label(line, "secondary"), False, False, 0)
            self.add_content(hero)
            self.add_content(self.row(Item("", "Connect Google account", "Opens a terminal that guides you",
                                           "dmon-plus", "lime"), callback=self.connect_account))
            back.grab_focus()
            return
        has = lambda addon: dmon_google.granted(account, addon)  # noqa: E731
        if tab != "overview" and not any(k == tab and (need is None or has(need))
                                         for k, _t, need in self.ACCOUNT_TABS):
            tab = self.account_tab = "overview"
        bar = box(False, 6, "acct-tabs")
        for key, title, need in self.ACCOUNT_TABS:
            if need and not has(need):
                continue
            chip = button(title, label(title), lambda k=key: self.show_account(k), "acct-tab")
            if key == tab:
                chip.get_style_context().add_class("active")
            bar.pack_start(chip, False, False, 0)
        self.add_content(bar)
        if tab == "overview":
            self.add_content(self.account_hero(account, has))
        getattr(self, f"account_{tab}")(account, has)
        back.grab_focus()

    def account_hero(self, account, has):
        card = box(True, 14, "acct-hero")
        top = box(False, 14)
        picture = dmon_account.avatar_path()
        avatar = (picture and photo(picture, 58)) or label(account["name"][:1].upper(), "acct-avatar", centered=True)
        avatar.set_valign(Gtk.Align.CENTER)
        top.pack_start(avatar, False, False, 0)
        who = box(True, 4)
        who.set_valign(Gtk.Align.CENTER)
        who.pack_start(label(account["name"], "acct-name"), False, False, 0)
        who.pack_start(label(account["email"], "secondary"), False, False, 0)
        status = dmon_google.status(account)
        pill = label(f"●  {status}", "acct-pill")
        pill.get_style_context().add_class("busy" if status.startswith("In ") else "free")
        holder = box(False)
        holder.pack_start(pill, False, False, 0)
        who.pack_start(holder, False, False, 4)
        top.pack_start(who, True, True, 0)
        meeting = dmon_google.joinable(account)
        if meeting:
            inner = box(False, 8)
            inner.pack_start(icon("dmon-video", 16), False, False, 0)
            inner.pack_start(label("Join"), False, False, 0)
            join = button(f"Join {meeting['title']}", inner, lambda link=meeting["meet"]: self.open_link(link),
                          "acct-join")
            join.set_tooltip_text(meeting["title"])
            join.set_valign(Gtk.Align.CENTER)
            top.pack_end(join, False, False, 0)
        card.pack_start(top, False, False, 0)

        today = [e for e in dmon_account.upcoming(account, 50)
                 if dmon_account.describe(e).startswith(("Now", "Today"))]
        tiles = [("dmon-clock", str(len(today)), "events today", lambda: self.show_account("overview"))]
        if has("tasks"):
            tiles.append(("dmon-check", str(len(account.get("tasks", []))), "open tasks",
                          lambda: self.show_account("overview")))
        if has("gmail"):
            tiles.append(("dmon-mail", compact((account.get("mail") or {}).get("unread", 0)), "unread",
                          lambda: self.show_account("mail")))
        if has("youtube"):
            tiles.append(("dmon-play", str(len((account.get("youtube") or {}).get("videos", []))), "new videos",
                          lambda: self.show_account("youtube")))
        if has("drive"):
            tiles.append(("dmon-drive", compact(len(account.get("drive", []))), "recent files",
                          lambda: self.show_account("drive")))
        grid = Gtk.Grid(column_spacing=8, column_homogeneous=True)
        for column, (glyph, value, caption, callback) in enumerate(tiles):
            inner = box(True, 2)
            head = box(False, 8)
            head.pack_start(icon(glyph, 15), False, False, 0)
            head.pack_start(label(value, "acct-stat-value"), False, False, 0)
            inner.pack_start(head, False, False, 0)
            inner.pack_start(label(caption, "acct-stat-caption"), False, False, 0)
            grid.attach(button(f"{value} {caption}", inner, callback, "acct-stat"), column, 0, 1, 1)
        card.pack_start(grid, False, False, 0)
        return card

    def account_section(self, title, action=None, callback=None):
        head = box(False, 8)
        head.pack_start(label(title, "acct-section"), True, True, 0)
        if action:
            head.pack_end(button(action, label(action, "acct-link"), callback, "acct-more"), False, False, 0)
        return head

    def account_attention(self, account):
        missing = dmon_google.missing_addons(account)
        if missing:
            names = {"calendar_write": "new events", "tasks": "Tasks", "contacts": "Contacts", "youtube": "YouTube",
                     "photos": "Photos", "drive": "Drive", "gmail": "Gmail"}
            self.add_content(self.row(Item("", "Turn on more add-ons", "Reconnect to allow: " +
                                           ", ".join(names[m] for m in missing), "dmon-plus", "blue"),
                                      callback=self.connect_account))
        for name, error in account.get("errors", {}).items():
            summary, link = dmon_google.explain_error(error)
            detail = ("Click to open, press Enable, then Sync now (allow a few minutes)" if link
                      else name.capitalize())
            self.add_content(self.row(Item("", summary, detail, "dialog-information-symbolic", "amber"),
                                      callback=(lambda url=link: self.open_link(url)) if link else (lambda: None),
                                      chevron=bool(link)))

    def account_overview(self, account, has):
        self.account_attention(account)
        columns = Gtk.Grid(column_spacing=12, column_homogeneous=True)
        agenda = box(True, 4, "acct-card")
        agenda.pack_start(self.account_section("Up next"), False, False, 2)
        events = dmon_account.upcoming(account, 5)
        if not events:
            agenda.pack_start(label("Nothing coming up. Enjoy the quiet.", "secondary"), False, False, 6)
        for event in events:
            line = box(False, 10)
            line.pack_start(color_bar(event.get("color", "")), False, False, 0)
            text = box(True, 2)
            text.pack_start(label(event["title"], "acct-item-title"), False, False, 0)
            text.pack_start(label(dmon_account.describe(event), "acct-item-meta"), False, False, 0)
            line.pack_start(text, True, True, 0)
            if event.get("meet"):
                chip = label("Join", "acct-chip")
                chip.get_style_context().add_class("live")
                chip.set_valign(Gtk.Align.CENTER)
                line.pack_end(chip, False, False, 0)
            agenda.pack_start(button(event["title"], line,
                                     lambda link=event.get("meet") or event.get("link", ""): self.open_link(link),
                                     "acct-line"), False, False, 0)
        if has("calendar_write"):
            agenda.pack_start(self.account_entry("Add event: Lunch with Sam Fri 1pm", "Add", ["event", "add"]),
                              False, False, 4)
        columns.attach(agenda, 0, 0, 1, 1)

        if has("tasks"):
            todo = box(True, 4, "acct-card")
            tasks = account.get("tasks", [])
            todo.pack_start(self.account_section(f"Tasks · {len(tasks)}" if tasks else "Tasks"), False, False, 2)
            if not tasks:
                todo.pack_start(label("All done. Nice.", "secondary"), False, False, 6)
            for task in tasks[:6]:
                todo.pack_start(self.task_row(task), False, False, 0)
            if len(tasks) > 6:
                todo.pack_start(label(f"+ {len(tasks) - 6} more in Google Tasks", "acct-item-meta"), False, False, 4)
            todo.pack_start(self.account_entry("Add a task", "Add", ["tasks", "add"]), False, False, 4)
            columns.attach(todo, 1, 0, 1, 1)
        self.add_content(columns)

        videos = (account.get("youtube") or {}).get("videos", []) if has("youtube") else []
        if videos:
            self.add_content(self.account_section("New on YouTube", "See all", lambda: self.show_account("youtube")))
            self.add_content(self.video_grid(videos[:3]))

        if has("gmail"):
            mail = account.get("mail") or {}
            self.add_content(self.account_section(f"Inbox · {mail.get('unread', 0):,} unread", "Open",
                                                  lambda: self.show_account("mail")))
            card = box(True, 2, "acct-card")
            for message in mail.get("recent", [])[:3]:
                card.pack_start(self.mail_row(message), False, False, 0)
            self.add_content(card)

        if has("photos"):
            inner = box(False, 12)
            inner.pack_start(icon("image-x-generic-symbolic", 22), False, False, 0)
            text = box(True, 2)
            text.pack_start(label("Wallpaper from Google Photos", "acct-item-title"), False, False, 0)
            text.pack_start(label("Pick photos in your browser; the first becomes your wallpaper",
                                  "acct-item-meta"), False, False, 0)
            inner.pack_start(text, True, True, 0)
            inner.pack_end(icon("go-next-symbolic", 14), False, False, 0)
            self.add_content(button("Wallpaper from Google Photos", inner, self.pick_photos, "acct-banner"))

    def account_youtube(self, account, has):
        videos = (account.get("youtube") or {}).get("videos", [])
        limit = getattr(self, "youtube_limit", 12)
        self.add_content(self.account_section(f"From your subscriptions · last 14 days"))
        if not videos:
            self.add_content(label("No new uploads from your subscriptions.", "secondary"))
            return
        self.add_content(self.video_grid(videos[:limit]))
        if len(videos) > limit:
            def more():
                self.youtube_limit = len(videos)
                self.show_account("youtube")
            self.add_content(button("Show more", label(f"Show {len(videos) - limit} more", centered=True), more,
                                    "acct-wide"))

    def account_mail(self, account, has):
        mail = account.get("mail") or {}
        head = box(False, 12, "acct-card")
        big = box(True, 0)
        big.pack_start(label(f"{mail.get('unread', 0):,}", "acct-big"), False, False, 0)
        big.pack_start(label("unread in your inbox", "secondary"), False, False, 0)
        head.pack_start(big, True, True, 0)
        open_gmail = button("Open Gmail", label("Open Gmail"),
                            lambda: self.open_link(dmon_google.mail_link(account["email"])), "acct-join")
        open_gmail.set_valign(Gtk.Align.CENTER)
        head.pack_end(open_gmail, False, False, 0)
        self.add_content(head)
        self.add_content(self.account_section("Latest"))
        card = box(True, 2, "acct-card")
        for message in mail.get("recent", []):
            card.pack_start(self.mail_row(message), False, False, 0)
        if not mail.get("recent"):
            card.pack_start(label("Inbox zero.", "secondary"), False, False, 6)
        self.add_content(card)
        self.add_content(label("Dmon sees sender and subject only, never message text.", "acct-item-meta"))

    def account_drive(self, account, has):
        files = account.get("drive", [])
        search_box = Gtk.SearchEntry(placeholder_text=f"Search {len(files)} recent files")
        search_box.get_style_context().add_class("account-entry")
        self.add_content(search_box)
        groups = (("All", lambda m: True),
                  ("Docs", lambda m: m.endswith(("document", "text/plain")) or "word" in m),
                  ("Sheets", lambda m: "spreadsheet" in m or "sheet" in m),
                  ("Slides", lambda m: "presentation" in m),
                  ("PDFs", lambda m: m == "application/pdf"),
                  ("Images", lambda m: m.startswith("image/")),
                  ("Videos", lambda m: m.startswith("video/")),
                  ("Folders", lambda m: m.endswith("folder")))
        chips = box(False, 6)
        self.add_content(chips)
        grid_holder = box(True, 0)
        self.add_content(grid_holder)
        state = {"group": getattr(self, "drive_group", "All")}

        def pick(name):
            state["group"] = self.drive_group = name
            for chip in chips.get_children():
                ctx = chip.get_style_context()
                (ctx.add_class if chip.dmon_group == name else ctx.remove_class)("active")
            refill()

        for name, test in groups:
            count = sum(1 for f in files if test(f.get("mime", "")))
            if count or name == "All":
                chip = button(name, label(f"{name} {count}"), lambda n=name: pick(n), "acct-tab")
                chip.dmon_group = name
                if name == state["group"]:
                    chip.get_style_context().add_class("active")
                chips.pack_start(chip, False, False, 0)
        chips.show_all()

        def refill(*_):
            for child in grid_holder.get_children():
                child.destroy()
            words = search_box.get_text().lower().split()
            test = dict(groups).get(state["group"], groups[0][1])
            found = [f for f in files if test(f.get("mime", ""))
                     and all(w in f["name"].lower() for w in words)][:24]
            grid = Gtk.Grid(column_spacing=8, row_spacing=8, column_homogeneous=True)
            for n, item in enumerate(found):
                grid.attach(self.drive_tile(item), n % 2, n // 2, 1, 1)
            if not found:
                grid.attach(label("No matching files.", "secondary"), 0, 0, 1, 1)
            grid_holder.pack_start(grid, False, False, 0)
            grid_holder.show_all()
        search_box.connect("search-changed", refill)
        refill()

    def account_settings(self, account, has):
        opts = dmon_google.settings()
        self.add_content(self.account_section("Notifications"))
        card = box(True, 2, "acct-card")
        rows = [("meeting_reminders", "Meeting reminders", f"{opts['reminder_minutes']} minutes before, with Join",
                 "dmon-bell"),
                ("dnd_in_meetings", "Do Not Disturb in meetings", "Silences notifications while a meeting runs",
                 "dmon-moon")]
        if has("gmail"):
            rows.append(("mail_notifications", "New mail", "Sender and subject of new messages", "dmon-mail"))
        for key, title, detail, glyph in rows:
            card.pack_start(self.switch_row(glyph, title, detail, opts[key],
                                            lambda on, k=key: dmon_google.save_settings(**{k: on})), False, False, 0)
        lead = box(False, 6)
        lead.pack_start(label("Remind me", "acct-item-meta"), False, False, 6)
        for minutes in (1, 5, 10, 15):
            chip = button(f"{minutes} minutes", label(f"{minutes} min"),
                          lambda m=minutes: (dmon_google.save_settings(reminder_minutes=m),
                                             self.show_account("settings")), "acct-tab")
            if opts["reminder_minutes"] == minutes:
                chip.get_style_context().add_class("active")
            lead.pack_start(chip, False, False, 0)
        card.pack_start(lead, False, False, 6)
        self.add_content(card)

        calendars = account.get("calendars", [])
        if calendars:
            self.add_content(self.account_section(f"Calendars · {len(calendars)}"))
            card = box(True, 2, "acct-card")
            for cal in calendars:
                card.pack_start(self.switch_row(
                    None, cal["name"], "Primary" if cal.get("primary") else "", not cal["hidden"],
                    lambda on, c=cal["id"]: self.account_run(["calendars", "show" if on else "hide", c]),
                    color=cal.get("color", "")), False, False, 0)
            self.add_content(card)

        if has("contacts"):
            self.add_content(label("Contacts: type a name in the launcher (Super+D) to copy their address.",
                                   "acct-item-meta"))
        self.account_attention(account)
        actions = box(False, 8)
        actions.pack_start(button("Sync now", label("Sync now"), lambda: self.sync_account(True), "acct-tab"),
                           False, False, 0)
        actions.pack_start(button("Open Google Calendar", label("Open Calendar"),
                                  lambda: self.open_link("https://calendar.google.com/"), "acct-tab"), False, False, 0)
        actions.pack_end(button("Disconnect", label("Disconnect"), self.confirm_disconnect, "danger"),
                         False, False, 0)
        self.add_content(actions)

    # small building blocks
    def task_row(self, task):
        line = box(False, 10)
        mark = icon("dmon-circle", 18)
        mark.set_valign(Gtk.Align.CENTER)
        line.pack_start(mark, False, False, 0)
        title = label(task["title"], "acct-item-title")
        line.pack_start(title, True, True, 0)
        when = due_text(task.get("due", ""))
        if when:
            chip = label(when, "acct-chip")
            if when in ("Overdue", "Today"):
                chip.get_style_context().add_class("live")
            chip.set_valign(Gtk.Align.CENTER)
            line.pack_end(chip, False, False, 0)

        def complete():
            if getattr(row, "done", False):
                return
            row.done = True
            title.set_markup(f"<s>{GLib.markup_escape_text(task['title'])}</s>")
            title.get_style_context().add_class("secondary")
            mark.set_from_surface(symbol_surface("dmon-check", 18, ICON_COLORS, "lime", ICON_SCALE))
            self.account_run(["tasks", "done", task["id"]])
        row = button(f"Complete {task['title']}", line, complete, "acct-line")
        row.set_tooltip_text("Click to mark as done")
        return row

    def mail_row(self, message):
        line = box(False, 12)
        sender = message.get("from") or "?"
        letter = label(sender.strip('"')[:1].upper() or "?", "acct-letter", centered=True)
        letter.set_valign(Gtk.Align.CENTER)
        line.pack_start(letter, False, False, 0)
        text = box(True, 2)
        text.pack_start(label(sender, "acct-item-title"), False, False, 0)
        text.pack_start(label(message.get("subject") or "(no subject)", "acct-item-meta"), False, False, 0)
        line.pack_start(text, True, True, 0)
        try:
            when = ago(float(message.get("time") or 0))
        except ValueError:
            when = ""
        if when:
            line.pack_end(label(when, "acct-item-meta"), False, False, 0)
        return button(sender, line, lambda link=message.get("link", ""): self.open_link(link), "acct-line")

    def video_grid(self, videos):
        grid = Gtk.Grid(column_spacing=10, row_spacing=12, column_homogeneous=True)
        width = max(160, int((self.panel_w - 188 - 120) / 3))
        for n, video in enumerate(videos):
            grid.attach(self.video_card(video, width), n % 3, n // 3, 1, 1)
        return grid

    def video_card(self, video, width):
        height = int(width * 9 / 16)
        card = box(True, 7)
        thumb = Gtk.Image()
        thumb.set_size_request(width, height)
        thumb.get_style_context().add_class("acct-thumb")
        card.pack_start(thumb, False, False, 0)
        self.load_thumb(video.get("id", ""), thumb, width, height)
        title = Gtk.Label(label=video["title"], xalign=0)
        title.set_line_wrap(True)
        title.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
        title.set_lines(2)
        title.set_ellipsize(Pango.EllipsizeMode.END)
        title.set_max_width_chars(1)
        title.set_hexpand(True)
        title.get_style_context().add_class("acct-vtitle")
        card.pack_start(title, False, False, 0)
        meta = video.get("channel", "")
        when = iso_ago(video.get("published", ""))
        card.pack_start(label(f"{meta} · {when}" if when else meta, "acct-item-meta"), False, False, 0)
        widget = button(video["title"], card, lambda link=video.get("link", ""): self.open_link(link), "acct-video")
        widget.set_tooltip_text(video["title"])
        return widget

    def drive_tile(self, item):
        kind = dmon_google.drive_kind(item.get("mime", ""))
        glyph = {"Folder": "folder-symbolic", "JPEG": "image-x-generic-symbolic", "PNG": "image-x-generic-symbolic",
                 "MP4": "dmon-play", "Slides": "dmon-screen", "Sheet": "view-grid-symbolic"}.get(kind, "dmon-file")
        line = box(False, 10)
        chip = icon(glyph, 18)
        chip.get_style_context().add_class("icon-chip")
        line.pack_start(chip, False, False, 0)
        text = box(True, 2)
        text.pack_start(label(item["name"], "acct-item-title"), False, False, 0)
        viewed = iso_ago(item.get("viewed") or item.get("modified") or "")
        text.pack_start(label(f"{kind} · {viewed}" if viewed else kind, "acct-item-meta"), False, False, 0)
        line.pack_start(text, True, True, 0)
        tile = button(item["name"], line, lambda link=item.get("link", ""): self.open_link(link), "acct-tile")
        tile.set_tooltip_text(item["name"])
        return tile

    def switch_row(self, glyph, title, detail, active, changed, color=""):
        line = box(False, 12, "acct-switch-row")
        if glyph:
            line.pack_start(icon(glyph, 18), False, False, 0)
        else:
            line.pack_start(color_bar(color, 26), False, False, 0)
        text = box(True, 2)
        text.set_valign(Gtk.Align.CENTER)
        text.pack_start(label(title, "acct-item-title"), False, False, 0)
        if detail:
            text.pack_start(label(detail, "acct-item-meta"), False, False, 0)
        line.pack_start(text, True, True, 0)
        toggle = Gtk.Switch(active=active)
        toggle.set_valign(Gtk.Align.CENTER)
        toggle.connect("notify::active", lambda sw, _p: changed(sw.get_active()))
        line.pack_end(toggle, False, False, 0)
        return line

    def load_thumb(self, video_id, image, width, height):
        if not re.fullmatch(r"[A-Za-z0-9_-]{6,20}", video_id or ""):
            return
        generation = self.account_gen
        path = THUMBS / f"{video_id}.jpg"

        def apply():
            if generation == self.account_gen:
                surface = rounded_picture(path, width, height, 12)
                if surface is not None:
                    image.set_from_surface(surface)
            return GLib.SOURCE_REMOVE

        def fetch():
            if not path.exists():
                try:
                    THUMBS.mkdir(parents=True, exist_ok=True, mode=0o700)
                    request = urllib.request.Request(f"https://i.ytimg.com/vi/{video_id}/mqdefault.jpg",
                                                     headers={"User-Agent": "Dmon"})
                    with urllib.request.urlopen(request, timeout=10) as response:
                        data = response.read(1 << 20)
                    partial = path.with_suffix(f".{os.getpid()}.part")
                    partial.write_bytes(data)
                    partial.replace(path)
                except (OSError, ValueError):
                    return
            GLib.idle_add(apply)

        if path.exists():
            apply()
        else:
            THUMB_POOL.submit(fetch)

    def account_entry(self, placeholder, action_name, command):
        row = box(False, 8)
        entry = Gtk.Entry(placeholder_text=placeholder)
        entry.get_style_context().add_class("account-entry")
        entry.set_hexpand(True)

        def submit(*_):
            text = entry.get_text().strip()
            if text:
                entry.set_sensitive(False)
                self.account_run(command + [text])
        entry.connect("activate", submit)
        row.pack_start(entry, True, True, 0)
        row.pack_start(button(action_name, label(action_name), submit), False, False, 0)
        return row

    def account_run(self, args):
        """Run a `dmon account` action in the background, then redraw the page."""
        def done(_output=""):
            self.fill_identity()
            if self.page == "account":
                self.show_account()
        try:
            proc = Gio.Subprocess.new([DMON, "account", *args],
                                      Gio.SubprocessFlags.STDOUT_SILENCE | Gio.SubprocessFlags.STDERR_PIPE)
        except GLib.Error as exc:
            self.error(str(exc))
            return

        def finished(process, result):
            try:
                _, _, stderr = process.communicate_utf8_finish(result)
            except GLib.Error:
                stderr = ""
            if not process.get_successful() and stderr:
                self.error(stderr.strip().splitlines()[-1])
            done()
        proc.communicate_utf8_async(None, None, finished)

    def toggle_google_setting(self, key):
        current = dmon_google.settings()[key]
        dmon_google.save_settings(**{key: not current})
        self.show_account()

    def pick_photos(self):
        terminal = next((app for app in ("kitty", "foot") if shutil.which(app)), None)
        if not terminal:
            self.error("Run 'dmon account photos' in a terminal.")
            return
        self.run_external([terminal, "--title", "Dmon Photos", "-e", "sh", "-c",
                           '"$0" account photos; printf "\\nPress Enter to close. "; read _', DMON],
                          toast=("Google Photos", "image-x-generic-symbolic", f"Dmon Photos,{terminal}"))

    def confirm_disconnect(self):
        self.reset_page("confirm")
        self.add_content(label("Disconnect this Google account?", "heading"))
        self.add_content(label("Removes the sign-in and cached events from this computer.", "secondary"))
        row = box(spacing=8)
        cancel = button("Cancel", label("Cancel"), self.show_account)
        accept = button("Disconnect", label("Disconnect"),
                        lambda: self.run_checked([DMON, "account", "disconnect"],
                                                 toast=("Google account", "dmon-clock", "Disconnecting")), "danger")
        row.pack_end(accept, False, False, 0)
        row.pack_end(cancel, False, False, 0)
        self.add_content(row)
        cancel.grab_focus()

    def connect_account(self):
        terminal = next((app for app in ("kitty", "foot") if shutil.which(app)), None)
        if not terminal:
            self.error("Run 'dmon account connect' in a terminal.")
            return
        self.run_external([terminal, "--title", "Dmon account", "-e", "sh", "-c",
                           '"$0" account connect; printf "\\nPress Enter to close. "; read _', DMON],
                          toast=("Google account", "dmon-clock", f"Dmon account,{terminal}"))

    def open_link(self, link):
        if not link.startswith("https://"):
            return
        announce_uri(link)
        try:
            Gio.AppInfo.launch_default_for_uri(link, None)
        except GLib.Error as exc:
            self.error(str(exc))
            return
        self.destroy()

    def update_nav(self):
        active = {"search": "home", "apps": "home", "pins": "home", "themes": "preferences",
                  "about": "preferences", "account": "preferences"}.get(self.page, self.page)
        for mode, (entry, glyph, name) in self.nav.items():
            context = entry.get_style_context()
            (context.add_class if mode == active else context.remove_class)("is-active")
            for child in glyph.get_children():
                child.destroy()
            image = themed_icon(name, 20, "on_accent" if mode == active else "fg")
            glyph.pack_start(image, False, False, 0)
            image.show()

    def on_panel_draw(self, widget, cr):
        alloc = widget.get_allocation()
        w, h = alloc.width, alloc.height
        if w <= 0 or h <= 0:
            return False

        cr.save()
        _rounded_rect(cr, 0.5, 0.5, w - 1, h - 1, CARD_RADIUS)
        cr.clip()

        colors = self.palette["colors"]
        light = self.palette["mode"] == "light"
        if self.bg_surface is not None:
            cr.set_source_surface(self.bg_surface, 0, 0)
            cr.paint()
        opacity = (0.95 if light else 0.89) if self.bg_surface is not None else 1.0
        cr.set_source_rgba(*_hex_rgba(colors["bg1" if light else "bg0"], opacity))
        cr.paint()
        cr.restore()

        # Gradient edge: accent at the top left fading into violet
        cr.save()
        _rounded_rect(cr, 0.75, 0.75, w - 1.5, h - 1.5, CARD_RADIUS - 0.5)
        edge = cairo.LinearGradient(0, 0, w, h)
        for stop, name, alpha in ((0, "accent", 0.9), (0.5, "border", 0.9), (1, "magenta", 0.7)):
            edge.add_color_stop_rgba(stop, *_hex_rgba(colors[name], alpha))
        cr.set_source(edge)
        cr.set_line_width(1.5)
        cr.stroke()
        cr.restore()
        return False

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
        if self.page == "about":
            self.show_about()

    def read_compositor(self, output):
        info = json.loads(output)
        name = "SwayFX" if info.get("sway_original_version") else "Sway"
        self.build_version = f"{name} {info['human_readable']}" if info.get("human_readable") else name
        self.session_label = self.build_version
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
        self.panel_w = max(720, min(PANEL[0], bounds.width - 48))
        self.panel_h = max(460, min(PANEL[1], bounds.height - 90))
        self.panel.set_size_request(self.panel_w, self.panel_h)
        self.refresh_backdrop()

        popup_motion._ensure_transparent(self, self.reveal, prefer_dark=self.palette["mode"] == "dark")
        self.show_all()
        self.entry.grab_focus()
        self.reveal.set_reveal_child(True)
        self.enable_outside_dismissal()
        self.load_file_index()
        GLib.idle_add(self.refresh_metadata)

    def refresh_metadata(self):
        if self.closed:
            return GLib.SOURCE_REMOVE
        self.metadata([DMON, "--version"], self.read_version)
        self.sync_account()
        self.metadata(["swaymsg", "-rt", "get_version"], self.read_compositor)
        return GLib.SOURCE_REMOVE

    def enable_outside_dismissal(self):
        display = self.get_display()
        if display.get_n_monitors() <= 1:
            return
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
            popup_motion._ensure_transparent(overlay, prefer_dark=self.palette["mode"] == "dark")
            self.dismiss_windows.append(overlay)
            overlay.show()

    def reset_page(self, page):
        self.page = page
        self.theme_rows.clear()
        self.file_cards.clear()
        self.results = []
        self.grid_entries = []
        self.selected_index = 0
        self.columns = 2
        self.stop_meters()
        self.notice.hide()
        for child in self.content.get_children():
            child.destroy()
        self.scroller.get_vadjustment().set_value(0)
        self.update_nav()

    def add_content(self, widget):
        self.content.pack_start(widget, False, False, 0)
        widget.show_all()
        return widget

    def _make_grid_button(self, item, index):
        cell = box(False, 14)
        app_gicon = self.app_icon(item)
        glyph_box = box(False, 0, "glyph")
        glyph_box.set_valign(Gtk.Align.CENTER)
        img = icon(app_gicon or item.icon, 30 if app_gicon else 22, item.tone)
        glyph_box.set_center_widget(img)
        cell.pack_start(glyph_box, False, False, 0)

        titles = box(True, 3)
        titles.set_valign(Gtk.Align.CENTER)
        for text, style in ((item.title, "item-title"), (item.description, "item-detail")):
            if text:
                line = label(text.splitlines()[0], style)
                line.set_max_width_chars(1)
                line.set_hexpand(True)
                titles.pack_start(line, False, False, 0)
        cell.pack_start(titles, True, True, 0)

        btn = button(item.title, cell, lambda selected=item: self.run_item(selected), "hub-item")
        btn.add_events(Gdk.EventMask.ENTER_NOTIFY_MASK | Gdk.EventMask.BUTTON_PRESS_MASK)
        btn.connect("enter-notify-event", lambda *_, i=index: (self.select_index(i), False)[1])
        btn.connect("button-press-event", lambda _, ev, selected=item: self._on_item_button_press(ev, selected))
        self.grid_entries.append((btn, item))
        return btn

    def _on_item_button_press(self, event, item):
        if event.button == 3 and (item.id in self.apps or item.id in {"@settings", "@themes", "@monitor"}):
            self.toggle_pin(item.id)
            return True
        return False

    def populate_grid(self, items):
        self.results = list(items)
        grid = Gtk.Grid(column_homogeneous=True, column_spacing=12, row_spacing=10)
        for index, item in enumerate(self.results):
            btn = self._make_grid_button(item, index)
            grid.attach(btn, index % 2, index // 2, 1, 1)
        if not self.results:
            self.add_content(label("No matches. Try another app or action.", "secondary"))
        else:
            self.add_content(grid)
            self.select_index(0, scroll=False)

    def select_index(self, index, scroll=True):
        if not self.grid_entries:
            return
        index = max(0, min(index, len(self.grid_entries) - 1))
        self.selected_index = index
        for i, (btn, _item) in enumerate(self.grid_entries):
            ctx = btn.get_style_context()
            selected = i == index
            if selected:
                ctx.add_class("is-selected")
            else:
                ctx.remove_class("is-selected")

        if scroll:
            btn = self.grid_entries[index][0]
            alloc = btn.get_allocation()
            vadj = self.scroller.get_vadjustment()
            if alloc.height > 0:
                top, page_size = vadj.get_value(), vadj.get_page_size()
                if alloc.y < top:
                    vadj.set_value(alloc.y)
                elif alloc.y + alloc.height > top + page_size:
                    vadj.set_value(alloc.y + alloc.height - page_size)

    def launch_selected(self):
        if self.grid_entries and 0 <= self.selected_index < len(self.grid_entries):
            self.run_item(self.grid_entries[self.selected_index][1])

    def app_icon(self, item):
        if item.id.startswith("@file:"):
            kind, _ = Gio.content_type_guess(item.id[6:], None)
            return Gio.content_type_get_icon(kind)
        if item.id in self.apps and (not item.icon or item.id in self.aliases):
            return self.apps[item.id].get_icon()
        return None

    def pinned_items(self):
        pinned = []
        for key in self.prefs.pins:
            item = self.aliases.get(key) or self.items.get(key)
            if item:
                pinned.append(item)
        return pinned

    def card(self, title, name, action=None):
        card = box(True, 10, "card")
        head = box(False, 10)
        head.pack_start(themed_icon(name, 18, "lime"), False, False, 0)
        head.pack_start(label(title, "card-title"), True, True, 0)
        if action:
            head.pack_end(action, False, False, 0)
        card.pack_start(head, False, False, 0)
        return card

    def tile(self, title, picture, callback, *styles):
        column = box(True, 6)
        holder = box(False, 0, "tile-icon")
        holder.set_halign(Gtk.Align.CENTER)
        holder.set_center_widget(picture)
        column.pack_start(holder, False, False, 0)
        name = label(title, "tile-name", centered=True)
        name.set_max_width_chars(11)
        column.pack_start(name, False, False, 0)
        return button(title, column, callback, "tile", *styles)

    def pinned_card(self):
        edit_content = box(False, 6)
        edit_content.pack_start(themed_icon("dmon-edit", 16, "lime"), False, False, 0)
        edit_content.pack_start(label("Edit"), False, False, 0)
        card = self.card("Pinned Applications", "dmon-pin",
                         button("Edit pinned applications", edit_content, self.show_pins, "link"))
        grid = Gtk.Grid(column_homogeneous=True, column_spacing=4, row_spacing=6)
        pinned = self.pinned_items()
        self.results = pinned
        self.columns = PIN_COLUMNS
        for index, item in enumerate(pinned):
            if item.id in PIN_SYMBOLS:
                gicon, (name, tone) = None, PIN_SYMBOLS[item.id]
            else:
                gicon, name, tone = self.app_icon(item), item.icon, item.tone
            widget = self.tile(PIN_NAMES.get(item.id, item.title),
                               icon(gicon or name, 36 if gicon else 28, tone),
                               lambda selected=item: self.run_item(selected))
            widget.connect("button-press-event",
                           lambda _, event, selected=item: self._on_item_button_press(event, selected))
            self.grid_entries.append((widget, item))
            grid.attach(widget, index % PIN_COLUMNS, index // PIN_COLUMNS, 1, 1)
        add = self.tile("Add App", themed_icon("dmon-plus", 28, "fg"),
                        self.show_all_apps, "add")
        grid.attach(add, len(pinned) % PIN_COLUMNS, len(pinned) // PIN_COLUMNS, 1, 1)
        card.pack_start(grid, False, False, 0)
        return card

    def show_all_apps(self):
        self.reset_page("apps")
        self.page_header("Add an app")
        self.add_content(label("Right-click an app to pin or unpin it.", "secondary"))
        self.populate_grid(sorted((item for key, item in self.items.items() if key in self.apps),
                                  key=lambda it: it.title.casefold()))

    def load_file_index(self):
        def work():
            paths = dash.user_files(Path.home())
            recent = dash.recent_files(paths, 6)
            GLib.idle_add(self.file_index_ready, paths, recent)

        threading.Thread(target=work, daemon=True).start()

    def file_index_ready(self, paths, recent):
        if self.closed:
            return GLib.SOURCE_REMOVE
        self.files = paths
        self.recent_files = recent
        for body, count in self.file_cards:
            self.fill_files_card(body, count)
        if self.page == "search" and self.entry.get_text().strip():
            selected = self.results[self.selected_index].id if self.results else None
            self.search_changed(self.entry)
            for index, item in enumerate(self.results):
                if item.id == selected:
                    self.select_index(index)
                    break
        return GLib.SOURCE_REMOVE

    def files_card(self, title, count):
        card = self.card(title, "dmon-file")
        body = box(True, 10)
        card.pack_start(body, False, False, 0)
        self.file_cards.append((body, count))
        self.fill_files_card(body, count)
        return card

    def fill_files_card(self, body, count):
        for child in body.get_children():
            child.destroy()
        for path, when in self.recent_files[:count]:
            row = box(False, 12)
            holder = box(False, 0, "file-icon")
            holder.set_center_widget(icon(self.app_icon(Item(f"@file:{path}", "", "", "")), 24))
            row.pack_start(holder, False, False, 0)
            names = box(True, 1)
            names.set_valign(Gtk.Align.CENTER)
            folder = str(path.parent).replace(str(Path.home()), "~", 1) + "/"
            for text, style in ((path.name, "file-name"), (folder, "secondary")):
                line = label(text, style)
                line.set_max_width_chars(1)
                line.set_hexpand(True)
                names.pack_start(line, False, False, 0)
            row.pack_start(names, True, True, 0)
            stamp = label(dash.age(when), "secondary")
            stamp.set_ellipsize(Pango.EllipsizeMode.NONE)
            stamp.set_valign(Gtk.Align.START)
            row.pack_end(stamp, False, False, 0)
            body.pack_start(button(path.name, row, lambda p=path: self.open_path(p), "file-row"),
                            False, False, 0)
        if not self.recent_files:
            text = "Loading recent files…" if self.files is None else "No files yet."
            body.pack_start(label(text, "secondary"), False, False, 0)
        body.show_all()

    def system_card(self):
        card = self.card("System", "dmon-screen")
        self.meters = {}
        for key, title, name in (("cpu", "CPU", "computer-symbolic"), ("ram", "RAM", "dmon-ram"),
                                 ("disk", "Home", "dmon-disk")):
            row = box(False, 12)
            row.pack_start(themed_icon(name, 24, "fg"), False, False, 0)
            title_label = label(title)
            title_label.set_size_request(38, -1)
            row.pack_start(title_label, False, False, 0)
            column = box(True, 5)
            value = label("…", "meter-value")
            value.set_xalign(1)
            value.set_ellipsize(Pango.EllipsizeMode.NONE)
            bar = Meter()
            column.pack_start(value, False, False, 0)
            column.pack_start(bar, False, False, 0)
            row.pack_start(column, True, True, 0)
            self.meters[key] = (value, bar)
            card.pack_start(row, False, False, 2)
        self.cpu_previous = None
        self.refresh_meters()
        self.meter_timer = GLib.timeout_add(1000, self.refresh_meters)
        return card

    def refresh_meters(self):
        def put(key, text, fraction):
            value, bar = self.meters[key]
            value.set_text(text)
            bar.set_fraction(max(0.0, min(1.0, fraction)))

        try:
            busy, total = dash.cpu_times(Path("/proc/stat").read_text())
            if self.cpu_previous:
                share = (busy - self.cpu_previous[0]) / max(1, total - self.cpu_previous[1])
                put("cpu", f"{share:.0%}", share)
            self.cpu_previous = busy, total
            used, size = dash.memory(Path("/proc/meminfo").read_text())
            put("ram", dash.gib(used, size), used / size)
            used, size = dash.disk(Path.home())
            put("disk", f"{used / 2**30:.0f} / {size / 2**30:.0f} GB", used / size)
        except (OSError, ValueError, KeyError):
            pass
        return GLib.SOURCE_CONTINUE

    def stop_meters(self):
        if self.meter_timer:
            GLib.source_remove(self.meter_timer)
            self.meter_timer = 0

    def go_home(self):
        if self.entry.get_text():
            self.entry.set_text("")
        else:
            self.build_home()
        self.entry.grab_focus()

    def build_home(self):
        self.reset_page("home")
        self.add_content(self.pinned_card())
        lower = box(False, 14)
        lower.pack_start(self.files_card("Recent Files", 3), True, True, 0)
        system = self.system_card()
        system.set_size_request(268, -1)
        lower.pack_start(system, False, False, 0)
        self.add_content(lower)

    def show_section(self, page):
        self.reset_page(page)
        if page == "recent":
            apps = [self.items[key] for key in self.prefs.recent if key in self.apps]
            if apps:
                self.populate_grid(apps[:6])
            self.add_content(self.files_card("Recent Files", 6))
        elif page == "files":
            folders = [Item(f"@file:{Path.home() / name}", name, "Open folder", "folder-symbolic", "lime")
                       for name in dash.FOLDERS if (Path.home() / name).is_dir()]
            self.populate_grid(folders)
            self.add_content(self.files_card("Recent Files", 3))
        elif page == "system":
            self.add_content(self.system_card())
            self.populate_grid([item for item in INTERNAL if item.id in {"@monitor", "@autolock"}]
                               + [item for item in QUICK if item.id == "@about"])
        elif page == "workspaces":
            self.metadata(["swaymsg", "-rt", "get_workspaces"], self.read_workspaces)
        self.entry.grab_focus()

    def read_workspaces(self, output):
        if self.page != "workspaces":
            return
        try:
            spaces = json.loads(output)
            items = [Item(f"@ws:{space['name']}", f"Workspace {space['name']}",
                          space["output"] + (" · current" if space["focused"] else ""),
                          "dmon-screen", "lime" if space["focused"] else "")
                     for space in spaces]
        except (ValueError, KeyError, TypeError):
            self.error("Could not read the workspaces.")
            return
        self.populate_grid(items)

    def open_path(self, path):
        announce_uri(str(path), Path(path).name)
        try:
            Gio.AppInfo.launch_default_for_uri(Path(path).as_uri(), None)
        except GLib.Error as exc:
            self.error(str(exc))
            return
        self.destroy()

    def screenshot_sound_enabled(self):
        cfg = CONFIG / "dmon/config.toml"
        try:
            data = tomllib.loads(cfg.read_text()) if cfg.is_file() else {}
            return data.get("sound", {}).get("screenshot", True) is not False
        except (OSError, tomllib.TOMLDecodeError):
            return True

    def _revert_sound_switch(self, switch, state, message):
        self._sound_guard = True
        try:
            switch.set_active(state)
        finally:
            self._sound_guard = False
        self.error(message)

    def set_screenshot_sound(self, switch, enabled):
        if self._sound_guard:
            return False
        try:
            proc = Gio.Subprocess.new(
                [DMON, "config", "set", "sound.screenshot", "true" if enabled else "false"],
                Gio.SubprocessFlags.STDERR_PIPE | Gio.SubprocessFlags.STDOUT_SILENCE,
            )
        except GLib.Error as exc:
            self.error(str(exc))
            return True

        def completed(process, result):
            try:
                _, _, err = process.communicate_utf8_finish(result)
                if not process.get_successful():
                    self._revert_sound_switch(
                        switch, not enabled, err.strip() if err and err.strip() else "Could not update sound setting."
                    )
            except GLib.Error as exc:
                self._revert_sound_switch(switch, not enabled, str(exc))

        proc.communicate_utf8_async(None, None, completed)
        return False

    def show_preferences(self):
        self.reset_page("preferences")
        self.populate_grid((*QUICK, *INTERNAL))
        card = self.card("Sound & Capture", "camera-photo-symbolic")
        row = box(spacing=10)
        titles = box(True, 2)
        titles.pack_start(label("Screenshot sound"), False, False, 0)
        titles.pack_start(label("Play camera shutter click on screenshot", "secondary"), False, False, 0)
        row.pack_start(titles, True, True, 0)
        toggle = Gtk.Switch(active=self.screenshot_sound_enabled(), valign=Gtk.Align.CENTER)
        toggle.get_accessible().set_name("Screenshot sound")
        toggle.connect("state-set", self.set_screenshot_sound)
        row.pack_end(toggle, False, False, 0)
        card.pack_start(row, False, False, 0)
        self.add_content(card)
        self.entry.grab_focus()

    def show_power(self):
        self.reset_page("power")
        self.populate_grid(POWER)
        self.entry.grab_focus()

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
                      callback or (lambda: self.run_item(item)), "hub-row")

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

    def show_about(self):
        self.reset_page("about")
        back = self.page_header("About Dmon")
        host = GLib.get_os_info("PRETTY_NAME") or "Linux"
        output_name = (self.output or {}).get("name", "Unavailable")
        active_theme = self.palette["name"]
        for title, value in (
            ("Dmon Desktop", self.version_number), ("Compositor", self.build_version),
            ("Session", "Wayland · Active" if self.output else "Wayland"),
            ("Output", output_name), ("Theme", str(active_theme)), ("Host", host),
        ):
            self.add_content(self.row_content(Item("", title, value, "dialog-information-symbolic")))
        back.grab_focus()

    def refresh_backdrop(self):
        wallpaper = _resolve_wallpaper()
        try:
            key = (wallpaper, wallpaper.stat().st_mtime_ns, self.panel_w, self.panel_h, ICON_SCALE) if wallpaper else None
        except OSError:
            key = None
        if key != self.wallpaper_key:
            self.wallpaper_key = key
            if not key:
                self.bg_surface = None
                self.panel.queue_draw()
            elif not self.backdrop_loading:
                self.load_backdrop(key)

    def load_backdrop(self, key):
        self.backdrop_loading = True

        def work():
            surface = _build_blurred_bg(*key)
            GLib.idle_add(self.backdrop_ready, key, surface)

        threading.Thread(target=work, daemon=True).start()

    def backdrop_ready(self, key, surface):
        self.backdrop_loading = False
        if not self.closed:
            if key == self.wallpaper_key:
                self.bg_surface = surface
                self.panel.queue_draw()
            elif self.wallpaper_key:
                self.load_backdrop(self.wallpaper_key)
        return GLib.SOURCE_REMOVE

    def refresh_appearance(self):
        palette = read_palette()
        if palette and palette != self.palette:
            self.get_style_context().add_class("hub-palette-switch")
            if self.palette_timer:
                GLib.source_remove(self.palette_timer)
            self.palette_timer = GLib.timeout_add(160, self.finish_palette_switch)
            self.palette = palette
            stylesheet(self)
            self.load_mark()
            refresh_icons(self.panel, palette["colors"])
            self.update_theme_rows()
            if self.page == "about":
                self.show_about()
            self.panel.queue_draw()
        self.refresh_backdrop()

    def finish_palette_switch(self):
        self.palette_timer = 0
        self.get_style_context().remove_class("hub-palette-switch")
        return GLib.SOURCE_REMOVE

    def update_theme_rows(self):
        for theme_id, (row, state) in self.theme_rows.items():
            active = theme_id == self.palette["id"]
            context = row.get_style_context()
            (context.add_class if active else context.remove_class)("theme-current")
            state.set_visible_child_name("active" if active else "arrow")

    def show_themes(self):
        self.reset_page("themes")
        back = self.page_header("Themes")
        for path in sorted((DATA / "branding/themes").glob("*.json")):
            theme = load_json(path)
            theme_id = path.stem
            item = Item("", str(theme.get("name", theme_id)), str(theme.get("description", "")),
                        "applications-graphics-symbolic", "fg")
            content = self.row_content(item)
            badge = box(spacing=5, name="theme-badge")
            badge.pack_start(themed_icon("object-select-symbolic", 13, "on_accent"), False, False, 0)
            badge.pack_start(label("Active"), False, False, 0)
            state = Gtk.Stack(valign=Gtk.Align.CENTER)
            arrow = icon("go-next-symbolic", 14)
            arrow.set_halign(Gtk.Align.END)
            state.add_named(arrow, "arrow")
            state.add_named(badge, "active")
            content.pack_end(state, False, False, 0)
            row = button(item.title, content, lambda selected=theme_id: self.run_checked(
                [DMON, "theme", "set", selected], applied=self.refresh_appearance,
                toast=("Applying theme", "applications-graphics-symbolic", "Applying")), "hub-row", "theme-row")
            self.theme_rows[theme_id] = (row, state)
            self.add_content(row)
        self.update_theme_rows()
        back.grab_focus()

    def show_pins(self, selected=None):
        self.reset_page("pins")
        back = self.page_header("Pinned applications")
        self.add_content(label("Right-click any app or press Ctrl+P to pin/unpin it.", "secondary"))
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
        words = normalized(query).split()
        files = [Item(f"@file:{path}", path.name, str(path.parent).replace(str(Path.home()), "~", 1), "")
                 for path in self.files or () if all(w in normalized(path.name) for w in words)]
        # Literal app matches first, then files, then scattered-letter app matches.
        found = search(self.items.values(), query, 24)
        exact = [item for item in found if all(
            w in normalized(f"{item.title} {item.description} {item.keywords}") for w in words)]
        self.populate_grid(exact + search(files, query, 8)
                           + [item for item in found if item not in exact])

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
        if self.entry.get_text().strip():
            self.search_changed(self.entry)
        else:
            self.build_home()
        self.entry.grab_focus()

    def key_pressed(self, _window, event):
        key = event.keyval
        ctrl = bool(event.state & Gdk.ModifierType.CONTROL_MASK)
        if key == Gdk.KEY_Escape:
            if self.page in {"confirm", "pins", "themes", "about", "preferences", "power",
                             "apps", "recent", "files", "system", "workspaces", "account"}:
                self.back()
            elif self.entry.get_text():
                self.entry.set_text("")
                self.entry.grab_focus()
            else:
                self.destroy()
            return True
        if ctrl and key in (Gdk.KEY_k, Gdk.KEY_K):
            self.entry.grab_focus()
            return True
        if key == Gdk.KEY_slash and not isinstance(self.get_focus(), Gtk.Entry):
            self.entry.grab_focus()
            return True
        if ctrl and key in (Gdk.KEY_p, Gdk.KEY_P) and self.grid_entries:
            item = self.grid_entries[self.selected_index][1]
            if item.id in self.apps or item.id in {"@settings", "@themes", "@monitor"}:
                self.toggle_pin(item.id)
                return True
        if key in (Gdk.KEY_Return, Gdk.KEY_KP_Enter) and self.grid_entries:
            if self.get_focus() in [e[0] for e in self.grid_entries] or (
                    self.get_focus() is self.entry and (self.page != "home" or self.keyboard_used())):
                self.launch_selected()
                return True
        if self.grid_entries and key in (Gdk.KEY_Down, Gdk.KEY_Up, Gdk.KEY_Left, Gdk.KEY_Right):
            focused = self.get_focus()
            if focused is self.entry or focused in [e[0] for e in self.grid_entries]:
                n = len(self.grid_entries)
                idx = self.selected_index
                if key == Gdk.KEY_Right:
                    self.select_index(min(idx + 1, n - 1))
                elif key == Gdk.KEY_Left:
                    self.select_index(max(idx - 1, 0))
                elif key == Gdk.KEY_Down:
                    if focused is self.entry and idx == 0:
                        self.grid_entries[0][0].grab_focus()
                    elif idx + self.columns < n:
                        self.select_index(idx + self.columns)
                elif key == Gdk.KEY_Up:
                    if idx - self.columns >= 0:
                        self.select_index(idx - self.columns)
                    else:
                        self.entry.grab_focus()
                return True
        return False

    def keyboard_used(self):
        return any(entry[0].get_style_context().has_class("is-selected") for entry in self.grid_entries)

    def run_item(self, item):
        if self.pending:
            return
        key = item.id
        if key.startswith("@file:"):
            self.open_path(key[6:])
            return
        if key.startswith("@ws:"):
            self.run_checked(["swaymsg", "workspace", json.dumps(key[4:])])
            return
        if key in self.apps:
            announce(self.apps[key])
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
                "@themes": self.show_themes, "@about": self.show_about,
                "@account": self.show_account}
        if key in view:
            view[key]()
            return
        if key in {"@restart", "@shutdown"} and self.prefs.confirm_power:
            self.confirm(item)
            return
        if key == "@wallpaper":
            self.run_external([DMON, "wallpaper", "pick"],
                              toast=("Dmon Studio", "applications-graphics-symbolic", "wallpaper"))
        elif key == "@shortcuts":
            self.run_external([str(CONFIG / "sway/show_keybindings.sh")],
                              toast=("Keybindings", "input-keyboard-symbolic", "wofi"))
        elif key == "@autolock":
            self.run_checked([DMON, "autolock", "toggle"],
                             toast=("Auto-lock", "changes-prevent-symbolic", "Updating"))
        elif key == "@screenshot-sound":
            value = "false" if self.screenshot_sound_enabled() else "true"
            self.run_checked([DMON, "config", "set", "sound.screenshot", value],
                             toast=("Screenshot sound", "camera-photo-symbolic", "Saving"))
        elif key == "@monitor":
            terminal = next((app for app in ("kitty", "foot") if shutil.which(app)), None)
            if terminal and shutil.which("btop"):
                self.run_external([terminal, "--title", "btop", "-e", "btop"],
                                  toast=("System monitor", "utilities-system-monitor-symbolic", f"btop,{terminal}"))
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

    def run_external(self, argv, toast=None):
        if toast:
            announce_cmd(toast[0], icon=toast[1], match=toast[2])
        try:
            Gio.Subprocess.new(argv, Gio.SubprocessFlags.NONE)
        except GLib.Error as exc:
            self.error(str(exc))
        else:
            self.destroy()

    def run_checked(self, argv, applied=None, toast=None):
        if self.pending:
            return
        try:
            proc = Gio.Subprocess.new(argv, Gio.SubprocessFlags.STDERR_PIPE | Gio.SubprocessFlags.STDOUT_SILENCE)
        except GLib.Error as exc:
            self.error(str(exc))
            return
        self.pending = True
        if toast:
            ident = proc.get_identifier() or ""
            if ident.isdigit():
                announce_action(toast[0], icon=toast[1], pid=int(ident), sub=toast[2], done="Done", delay=0.12)

        def completed(process, result):
            self.pending = False
            try:
                _, _, err = process.communicate_utf8_finish(result)
                if process.get_successful():
                    if applied is None:
                        self.destroy()
                    else:
                        applied()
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
