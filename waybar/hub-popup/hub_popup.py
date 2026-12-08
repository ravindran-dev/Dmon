#!/usr/bin/env python3
"""Dmon Command Hub, a centered glassmorphic GTK layer-shell launcher."""
from __future__ import annotations

import argparse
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
WALLPAPER_STATE = CONFIG / "sway/graphite/wallpaper.json"
WALLPAPER_FALLBACK = CONFIG / "sway/graphite/wallpaper.png"
HUB_CACHE = CACHE / "dmon-hub"
DMON = shutil.which("dmon") or str(Path.home() / ".local/bin/dmon")

BANNER_HEIGHT = 112
CARD_RADIUS = 16

POWER = (
    Item("@lock", "Lock", "Secure this session", "system-lock-screen-symbolic", keywords="screen"),
    Item("@suspend", "Sleep", "Suspend the computer", "weather-clear-night-symbolic", keywords="suspend"),
    Item("@logout", "Logout", "End the Sway session", "system-log-out-symbolic", keywords="sign out exit"),
    Item("@restart", "Restart", "Reboot the computer", "system-reboot-symbolic", keywords="reboot"),
    Item("@shutdown", "Shutdown", "Power off the computer", "system-shutdown-symbolic", "danger", "power off"),
)
QUICK = (
    Item("@themes", "Themes", "Change the desktop palette", "applications-graphics-symbolic", "violet", "appearance"),
    Item("@wallpaper", "Wallpapers", "Choose a desktop background", "image-x-generic-symbolic", "blue", "wallpaper"),
    Item("@shortcuts", "Keybindings", "Find your Sway bindings", "input-keyboard-symbolic", "lime", "keyboard shortcuts"),
    Item("@about", "About Dmon", "Desktop and system information", "dialog-information-symbolic", "lime", "version system information"),
)
INTERNAL = (
    Item("@settings", "Desktop preferences", "Customize your experience", "preferences-desktop-symbolic", "lime"),
    Item("@pins", "Edit pinned apps", "Add, remove or reorder apps", "view-grid-symbolic", "lime", "favorites recent"),
    Item("@monitor", "System monitor", "Open btop", "utilities-system-monitor-symbolic", "mint", "cpu ram memory"),
    Item("@autolock", "Toggle auto-lock", "Enable or disable automatic screen lock", "changes-prevent-symbolic", "lime", "idle screen lock"),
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


def _build_blurred_bg(width, height, scale):
    wp = _resolve_wallpaper()
    if wp is None:
        return None
    try:
        mtime = wp.stat().st_mtime_ns
    except OSError:
        return None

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
            for old in HUB_CACHE.glob("bg-*.png"):
                if old != cached:
                    old.unlink(missing_ok=True)
            surf.write_to_png(str(cached))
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


def icon(value, size=20, tone=""):
    if isinstance(value, str) and value in SYMBOLS:
        return symbol(value, size, ICON_COLORS, tone, ICON_SCALE)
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
        self.grid_entries = []
        self.selected_index = 0
        self.pending = False
        self.dismiss_windows = []
        self.bg_surface = None
        self.panel_w = 740
        self.panel_h = 440
        self.session_label = "Sway" if self.output else "Wayland"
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
        self.connect("destroy", lambda *_: self.on_closed())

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

        # Top blurred-wallpaper banner with centered pill search bar
        banner = box(True, 0)
        banner.set_size_request(-1, BANNER_HEIGHT)
        self.entry = Gtk.Entry(placeholder_text="Search")
        self.entry.get_style_context().add_class("hub-search")
        self.entry.set_icon_from_icon_name(Gtk.EntryIconPosition.PRIMARY, "system-search-symbolic")
        self.entry.set_icon_sensitive(Gtk.EntryIconPosition.SECONDARY, False)
        self.entry.connect("icon-release", lambda _, position, event:
                           self.entry.set_text("") if position == Gtk.EntryIconPosition.SECONDARY else None)
        self.entry.connect("changed", self.search_changed)
        self.entry.connect("activate", lambda *_: self.launch_selected())
        self.entry.get_accessible().set_name("Search Dmon Command Hub")
        self.entry.set_halign(Gtk.Align.CENTER)
        self.entry.set_valign(Gtk.Align.CENTER)
        self.entry.set_size_request(480, -1)
        banner.pack_start(self.entry, True, True, 0)
        self.panel.pack_start(banner, False, False, 0)

        # Bottom body: 2-column scrollable grid + right vertical circular rail
        body = box(False, 16)
        body.set_margin_top(16)
        body.set_margin_bottom(18)
        body.set_margin_start(22)
        body.set_margin_end(20)

        left_col = box(True, 8)
        left_col.pack_start(self.notice, False, False, 0)
        self.scroller = Gtk.ScrolledWindow()
        self.scroller.get_style_context().add_class("hub-scroll")
        self.scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.content = box(True, 8)
        self.scroller.add(self.content)
        left_col.pack_start(self.scroller, True, True, 0)
        body.pack_start(left_col, True, True, 0)

        self.rail = self.build_rail()
        body.pack_end(self.rail, False, False, 0)
        self.panel.pack_start(body, True, True, 0)

        self.build_home()

    def on_panel_draw(self, widget, cr):
        alloc = widget.get_allocation()
        w, h = alloc.width, alloc.height
        if w <= 0 or h <= 0:
            return False

        cr.save()
        _rounded_rect(cr, 0.5, 0.5, w - 1, h - 1, CARD_RADIUS)
        cr.clip()

        if self.bg_surface is not None:
            cr.set_source_surface(self.bg_surface, 0, 0)
            cr.paint()
        else:
            cr.set_source_rgba(*_hex_rgba(ICON_COLORS.get("bg1", "#101419"), 0.96))
            cr.paint()

        # Top banner scrim: translucent so the blurred wallpaper shines through
        bg0 = ICON_COLORS.get("bg0", "#090B0E")
        grad = cairo.LinearGradient(0, 0, 0, BANNER_HEIGHT)
        grad.add_color_stop_rgba(0.0, *_hex_rgba(bg0, 0.24))
        grad.add_color_stop_rgba(1.0, *_hex_rgba(bg0, 0.46))
        cr.set_source(grad)
        cr.rectangle(0, 0, w, BANNER_HEIGHT)
        cr.fill()

        # Bottom body glass overlay: deep translucent contrast over wallpaper
        cr.set_source_rgba(*_hex_rgba(bg0, 0.78))
        cr.rectangle(0, BANNER_HEIGHT, w, max(0, h - BANNER_HEIGHT))
        cr.fill()

        # Subtle horizontal divider between banner and body
        cr.set_source_rgba(*_hex_rgba(ICON_COLORS.get("fg", "#F4F6F8"), 0.09))
        cr.rectangle(0, BANNER_HEIGHT, w, 1)
        cr.fill()
        cr.restore()

        # Crisp accent border around the rounded popup
        cr.save()
        _rounded_rect(cr, 0.75, 0.75, w - 1.5, h - 1.5, CARD_RADIUS - 0.5)
        cr.set_source_rgba(*_hex_rgba(ICON_COLORS.get("accent", "#B8F53D"), 0.85))
        cr.set_line_width(1.5)
        cr.stroke()
        cr.restore()
        return False

    def build_rail(self):
        rail = box(True, 0)
        rail.set_valign(Gtk.Align.FILL)
        self.rail_buttons = {}
        specs = (
            ("home", "Apps", "view-grid-symbolic", lambda: (self.entry.set_text(""), self.build_home(), self.entry.grab_focus())),
            ("preferences", "Quick Access & Settings", "preferences-desktop-symbolic", self.show_preferences),
            ("terminal", "Open Terminal", "utilities-terminal-symbolic", self.launch_terminal),
            ("power", "Power & Session", "system-shutdown-symbolic", self.show_power),
        )
        for idx, (mode, tip, sym, cb) in enumerate(specs):
            btn = Gtk.Button()
            btn.get_style_context().add_class("rail-btn")
            btn.get_accessible().set_name(tip)
            btn.set_tooltip_text(tip)
            btn.set_halign(Gtk.Align.CENTER)
            btn.set_valign(Gtk.Align.CENTER)
            btn.connect("clicked", lambda *_, fn=cb: fn())
            self.rail_buttons[mode] = (btn, sym)
            wrap = box(True, 0)
            wrap.pack_start(btn, True, False, 0)
            rail.pack_start(wrap, True, True, 0)
        self.update_rail()
        return rail

    def update_rail(self):
        active_mode = self.page
        if active_mode in {"search", "pins"}:
            active_mode = "home"
        elif active_mode in {"themes", "about"}:
            active_mode = "preferences"
        elif active_mode == "confirm":
            active_mode = "power"

        for mode, (btn, sym) in self.rail_buttons.items():
            ctx = btn.get_style_context()
            is_active = mode == active_mode
            if is_active:
                ctx.add_class("is-active")
            else:
                ctx.remove_class("is-active")
            for child in btn.get_children():
                btn.remove(child)
            img = symbol(sym, 18, ICON_COLORS, "on_accent" if is_active else "fg", ICON_SCALE)
            btn.add(img)
            img.show()

    def launch_terminal(self):
        terminal = next((app for app in ("kitty", "foot", "alacritty") if shutil.which(app)), None)
        if terminal:
            self.run_external([terminal])
        else:
            self.error("No supported terminal found.")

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
        self.panel_w = max(420, min(740, bounds.width - 48))
        self.panel_h = max(340, min(440, bounds.height - 80))
        self.panel.set_size_request(self.panel_w, self.panel_h)
        self.entry.set_size_request(min(480, self.panel_w - 100), -1)
        self.bg_surface = _build_blurred_bg(self.panel_w, self.panel_h, ICON_SCALE)

        popup_motion._ensure_transparent(self, self.reveal)
        self.show_all()
        self.entry.grab_focus()
        self.reveal.set_reveal_child(True)
        self.enable_outside_dismissal()
        self.metadata([DMON, "--version"], self.read_version)
        self.metadata(["swaymsg", "-rt", "get_version"], self.read_compositor)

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
            popup_motion._ensure_transparent(overlay)
            self.dismiss_windows.append(overlay)
            overlay.show()

    def reset_page(self, page):
        self.page = page
        self.results = []
        self.grid_entries = []
        self.selected_index = 0
        self.notice.hide()
        for child in self.content.get_children():
            child.destroy()
        self.scroller.get_vadjustment().set_value(0)
        self.update_rail()

    def add_content(self, widget):
        self.content.pack_start(widget, False, False, 0)
        widget.show_all()
        return widget

    def _make_grid_button(self, item, index):
        cell = box(False, 12)
        app_gicon = self.app_icon(item)
        glyph_box = box(False, 0)
        glyph_box.set_size_request(28, 28)
        glyph_box.set_valign(Gtk.Align.CENTER)
        is_symbolic = app_gicon is None
        img = icon(app_gicon or item.icon, 28 if app_gicon else 20, item.tone)
        glyph_box.pack_start(img, True, False, 0)
        cell.pack_start(glyph_box, False, False, 0)

        title = label(item.title)
        title.set_valign(Gtk.Align.CENTER)
        cell.pack_start(title, True, True, 0)

        btn = button(item.title, cell, lambda selected=item: self.run_item(selected), "hub-item")
        btn.add_events(Gdk.EventMask.ENTER_NOTIFY_MASK | Gdk.EventMask.BUTTON_PRESS_MASK)
        btn.connect("enter-notify-event", lambda *_, i=index: (self.select_index(i), False)[1])
        btn.connect("button-press-event", lambda _, ev, selected=item: self._on_item_button_press(ev, selected))
        self.grid_entries.append((btn, item, glyph_box, is_symbolic))
        return btn

    def _on_item_button_press(self, event, item):
        if event.button == 3 and (item.id in self.apps or item.id in {"@settings", "@themes", "@monitor"}):
            self.toggle_pin(item.id)
            return True
        return False

    def populate_grid(self, items):
        self.results = list(items)
        grid = Gtk.Grid(column_homogeneous=True, column_spacing=12, row_spacing=8)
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
        for i, (btn, item, glyph_box, is_symbolic) in enumerate(self.grid_entries):
            ctx = btn.get_style_context()
            selected = i == index
            if selected:
                ctx.add_class("is-selected")
            else:
                ctx.remove_class("is-selected")
            if is_symbolic:
                for child in glyph_box.get_children():
                    glyph_box.remove(child)
                img = icon(item.icon, 20, "on_accent" if selected else item.tone)
                glyph_box.pack_start(img, True, False, 0)
                img.show()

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
        if item.id in self.apps and (not item.icon or item.id in self.aliases):
            return self.apps[item.id].get_icon()
        return None

    def home_items(self):
        seen = set()
        ordered = []
        for key in self.prefs.pins:
            if key in self.items and key not in seen:
                seen.add(key)
                ordered.append(self.aliases.get(key, self.items[key]))
        if self.prefs.show_recent:
            for key in self.prefs.recent:
                if key in self.apps and key not in seen:
                    seen.add(key)
                    ordered.append(self.items[key])
        remaining = sorted(
            (item for key, item in self.items.items() if key in self.apps and key not in seen),
            key=lambda it: it.title.casefold(),
        )
        ordered.extend(remaining)
        return ordered[:24]

    def build_home(self):
        self.reset_page("home")
        self.populate_grid(self.home_items())

    def show_preferences(self):
        self.reset_page("preferences")
        self.populate_grid((*QUICK, *INTERNAL))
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
        self.populate_grid(search(self.items.values(), query))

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
            if self.page in {"confirm", "pins", "themes", "about", "preferences", "power"}:
                self.back()
            elif self.entry.get_text():
                self.entry.set_text("")
                self.entry.grab_focus()
            else:
                self.destroy()
            return True
        if key == Gdk.KEY_slash and self.get_focus() is not self.entry:
            self.entry.grab_focus()
            return True
        if ctrl and key in (Gdk.KEY_p, Gdk.KEY_P) and self.grid_entries:
            item = self.grid_entries[self.selected_index][1]
            if item.id in self.apps or item.id in {"@settings", "@themes", "@monitor"}:
                self.toggle_pin(item.id)
                return True
        if key in (Gdk.KEY_Return, Gdk.KEY_KP_Enter) and self.grid_entries:
            if self.get_focus() is self.entry or self.get_focus() in [e[0] for e in self.grid_entries]:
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
                    elif idx + 2 < n:
                        self.select_index(idx + 2)
                elif key == Gdk.KEY_Up:
                    if idx - 2 >= 0:
                        self.select_index(idx - 2)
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
        elif key == "@autolock":
            self.run_checked([DMON, "autolock", "toggle"])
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
