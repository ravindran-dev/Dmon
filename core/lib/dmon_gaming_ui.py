"""Dmon's theme-aware GTK gaming dashboard."""
from dataclasses import dataclass, replace
from datetime import datetime
import json
import logging
import math
import os
from pathlib import Path
from queue import Queue
import re
import shlex
import shutil
from threading import Thread
from time import monotonic
from urllib.parse import urlencode
from uuid import uuid4

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("GioUnix", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GioUnix, GLib, Gtk, Pango

import cairo
import dmon_gaming as gaming
import dmon_gaming_art as game_art
import dmon_gaming_library as library
import dmon_gaming_stores as stores
import dmon_theme


APP_ID = "org.dmon.Gaming"
LOG = logging.getLogger("dmon.gaming")
ASSETS = next(base / "assets/gaming" for base in (Path(__file__).resolve().parents[1],
                                                  Path(__file__).resolve().parents[2])
              if (base / "assets/gaming/dashboard.css").is_file())
HERO = ASSETS / "expedition.jpg"
LOGO = ASSETS / "gamepad-master.png"
CLIENTS = {"steam.desktop", "com.valvesoftware.Steam.desktop", "lutris.desktop",
           "net.lutris.Lutris.desktop", "heroic.desktop", "com.heroicgameslauncher.hgl.desktop",
           "com.usebottles.bottles.desktop"}
PAGES = (
    ("Home", "go-home-symbolic"), ("Library", "view-grid-symbolic"),
    ("Store", "system-software-install-symbolic"), ("Game Pass", "applications-games-symbolic"),
    ("Achievements", "emblem-favorite-symbolic"), ("Friends & Party", "system-users-symbolic"),
    ("Downloads", "folder-download-symbolic"), ("Settings", "emblem-system-symbolic"),
)
STORE = "https://store.steampowered.com/"
CLOUD = "https://www.xbox.com/play"
FORTNITE_CLOUD = "https://www.xbox.com/play/games/fortnite/BT5P2X999VH2"
FORTNITE_LINUX = "https://www.epicgames.com/help/c-34254770/c-38015632/can-i-play-fortnite-on-linux-a22610900"
STEAM_CHAT = "https://steamcommunity.com/chat/"


def style(widget, *classes):
    for name in classes:
        widget.get_style_context().add_class(name)
    return widget


def text(value, *classes, wrap=False, width=None):
    label = style(Gtk.Label(label=value, xalign=0), *classes)
    if wrap:
        label.set_line_wrap(True)
        label.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
    elif width:
        label.set_ellipsize(Pango.EllipsizeMode.END)
    if width:
        label.set_max_width_chars(width)
    return label


def col(spacing=8):
    return Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=spacing)


def row(spacing=8):
    return Gtk.Box(spacing=spacing)


def push(box, widget, expand=False):
    box.pack_start(widget, expand, expand, 0)
    return widget


LINE_ICONS = {
    "go-home-symbolic": (((2, 9, 10, 2, 18, 9), (4, 8, 4, 17, 8, 17, 8, 12, 12, 12, 12, 17, 16, 17, 16, 8)), ()),
    "view-grid-symbolic": (((3, 3, 8, 3, 8, 8, 3, 8, 3, 3), (12, 3, 17, 3, 17, 8, 12, 8, 12, 3),
                            (3, 12, 8, 12, 8, 17, 3, 17, 3, 12), (12, 12, 17, 12, 17, 17, 12, 17, 12, 12)), ()),
    "system-software-install-symbolic": (((3, 6, 17, 6, 18, 17, 2, 17, 3, 6), (7, 8, 7, 4, 9, 2, 11, 2, 13, 4, 13, 8)), ()),
    "applications-games-symbolic": (((6, 5, 14, 5, 16.5, 7, 18, 13, 17, 15, 15, 15, 12, 12, 8, 12, 5, 15, 3, 15,
                                       2, 13, 3.5, 7, 6, 5), (4.8, 9, 8, 9), (6.4, 7.4, 6.4, 10.6)),
                                    ((13, 8.7, .45), (15, 10, .45))),
    "emblem-favorite-symbolic": (((6, 3, 14, 3, 14, 8, 12, 11, 8, 11, 6, 8, 6, 3),
                                  (6, 5, 3, 5, 3, 7, 4.5, 9, 6.6, 9), (14, 5, 17, 5, 17, 7, 15.5, 9, 13.4, 9),
                                  (10, 11, 10, 16), (6.5, 17, 13.5, 17)), ()),
    "system-users-symbolic": (((2, 16, 2, 14, 4, 12, 9, 12, 11, 14, 11, 16),
                               (13, 12, 16, 12, 18, 14, 18, 16)), ((6.5, 7, 2.5), (14.5, 7.5, 2))),
    "folder-download-symbolic": (((10, 2.5, 10, 12), (6.5, 8.5, 10, 12, 13.5, 8.5),
                                   (3, 12.5, 3, 17, 17, 17, 17, 12.5)), ()),
    "emblem-system-symbolic": (((8, 2.5, 12, 2.5, 12.7, 5, 15, 5.3, 17.2, 8.6, 15.8, 10, 17.2, 11.4, 15, 14.7,
                                 12.7, 15, 12, 17.5, 8, 17.5, 7.3, 15, 5, 14.7, 2.8, 11.4, 4.2, 10,
                                 2.8, 8.6, 5, 5.3, 7.3, 5, 8, 2.5),), ((10, 10, 2.6),)),
    "media-playback-start-symbolic": (((6, 3, 16, 10, 6, 17, 6, 3),), ()),
    "media-playback-pause-symbolic": (((7, 4, 7, 16), (13, 4, 13, 16)), ()),
    "window-close-symbolic": (((5, 5, 15, 15), (15, 5, 5, 15)), ()),
    "starred-symbolic": (((10, 2.5, 12.4, 7.3, 17.7, 8.1, 13.9, 11.8, 14.8, 17, 10, 14.5, 5.2, 17,
                           6.1, 11.8, 2.3, 8.1, 7.6, 7.3, 10, 2.5),), ()),
    "launch-power": (((11.5, 2, 4, 11, 9, 11, 8.5, 18, 16, 9, 11, 9, 11.5, 2),), ()),
    "power-gauge": (((4, 15, 2.5, 12, 2.5, 9, 4.5, 5, 8, 3, 12, 3, 15.5, 5, 17.5, 9, 17.5, 12, 16, 15),
                     (10, 12, 13.5, 7.5)), ((10, 12, .7),)),
    "launch-gpu": (((5, 3, 15, 3, 17, 5, 17, 15, 15, 17, 5, 17, 3, 15, 3, 5, 5, 3),
                    (7, 1.5, 7, 3), (13, 1.5, 13, 3), (7, 17, 7, 18.5), (13, 17, 13, 18.5)), ((10, 10, 3.2),)),
    "launch-overlay": (((3, 4, 17, 4, 17, 16, 3, 16, 3, 4), (5.5, 11, 8, 11, 9.5, 7, 12, 13, 13.5, 10, 15, 10)), ()),
    "launch-terminal": (((3, 4, 17, 4, 17, 16, 3, 16, 3, 4),
                         (6, 7, 9, 10, 6, 13), (11, 13, 14, 13)), ()),
    "edit-copy-symbolic": (((7, 7, 16, 7, 16, 17, 7, 17, 7, 7), (4, 13, 4, 3, 13, 3, 13, 5)), ()),
    "web-browser-symbolic": (((9, 4, 4, 4, 4, 16, 16, 16, 16, 11), (11, 4, 16, 4, 16, 9), (16, 4, 9, 11)), ()),
    "emblem-ok-symbolic": (((4.5, 10, 8.2, 14, 16, 6),), ()),
}


class LineIcon(Gtk.DrawingArea):
    def __init__(self, name, size):
        super().__init__(width_request=size, height_request=size, halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER)
        self.lines, self.circles = LINE_ICONS[name]
        style(self, "line-icon")
        self.connect("draw", self.paint)

    def paint(self, widget, cr):
        fg = widget.get_style_context().get_color(widget.get_state_flags())
        cr.set_source_rgba(fg.red, fg.green, fg.blue, fg.alpha)
        width, height = widget.get_allocated_width(), widget.get_allocated_height()
        size = min(width, height)
        cr.translate((width - size) / 2, (height - size) / 2)
        cr.scale(size / 20, size / 20)
        cr.set_line_width(1.5)
        cr.set_line_cap(cairo.LINE_CAP_ROUND)
        cr.set_line_join(cairo.LINE_JOIN_ROUND)
        for path in self.lines:
            points = iter(path)
            cr.move_to(next(points), next(points))
            for x, y in zip(points, points):
                cr.line_to(x, y)
        for x, y, radius in self.circles:
            cr.new_sub_path()
            cr.arc(x, y, radius, 0, math.tau)
        cr.stroke()
        return False


def icon(name, size=16):
    if name == "input-gaming-symbolic":
        name = "applications-games-symbolic"
    if name in LINE_ICONS:
        return LineIcon(name, size)
    image = Gtk.Image.new_from_icon_name(name, Gtk.IconSize.MENU)
    image.set_pixel_size(size)
    return image


class WindowGlyph(Gtk.DrawingArea):
    def __init__(self, action):
        super().__init__(width_request=14, height_request=14, halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER)
        self.action = action
        self.connect("draw", self.paint)

    def paint(self, widget, cr):
        parent = widget.get_parent()
        fg = parent.get_style_context().get_color(parent.get_state_flags())
        cr.set_source_rgba(fg.red, fg.green, fg.blue, fg.alpha)
        cr.set_line_width(1.25)
        cr.set_line_cap(cairo.LINE_CAP_ROUND)
        cr.set_line_join(cairo.LINE_JOIN_ROUND)
        if self.action == "minimize":
            cr.move_to(3, 8.5)
            cr.line_to(11, 8.5)
        elif self.action == "maximize":
            cr.rectangle(3, 3, 8, 8)
        elif self.action == "restore":
            cr.move_to(5.5, 3)
            cr.line_to(11, 3)
            cr.line_to(11, 8.5)
            cr.rectangle(3, 5.5, 5.5, 5.5)
        else:
            cr.move_to(3.7, 3.7)
            cr.line_to(10.3, 10.3)
            cr.move_to(10.3, 3.7)
            cr.line_to(3.7, 10.3)
        cr.stroke()
        return False


def button(title, callback, *classes, glyph=None):
    result = style(Gtk.Button(), *classes)
    result.set_tooltip_text(title)
    result.get_accessible().set_name(title)
    if glyph:
        image = icon(glyph)
        if "tool-icon" in classes or "favorite" in classes:
            image.set_halign(Gtk.Align.CENTER)
            image.set_valign(Gtk.Align.CENTER)
            result.add(image)
        else:
            content = row(7)
            push(content, image)
            push(content, text(title), True)
            result.add(content)
    else:
        result.set_label(title)
    result.connect("clicked", lambda _button: callback())
    return result


def scroll(child, horizontal=False):
    view = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.AUTOMATIC if horizontal else Gtk.PolicyType.NEVER,
                              vscrollbar_policy=Gtk.PolicyType.NEVER if horizontal else Gtk.PolicyType.AUTOMATIC)
    view.add(child)
    return view


def clear(widget):
    for child in widget.get_children():
        widget.remove(child)


def gib(value):
    return f"{value / 2**30:.1f} GiB"


def profile_name(value):
    return gaming.PROFILE_NAMES.get(value, "Unavailable")


def load_pixbuf(path, width=1400, height=800):
    if not path:
        return None
    try:
        return GdkPixbuf.Pixbuf.new_from_file_at_scale(str(path), width, height, True)
    except GLib.Error:
        return None


def rounded(cr, width, height, size):
    cr.new_sub_path()
    for x, y, start in ((width-size, size, -90), (width-size, height-size, 0),
                        (size, height-size, 90), (size, size, 180)):
        cr.arc(x, y, size, math.radians(start), math.radians(start+90))
    cr.close_path()


class Artwork(Gtk.DrawingArea):
    def __init__(self, path, height, emblem=None, hero=False):
        super().__init__(height_request=height)
        self.symbol = emblem
        self.hero = hero
        self.pixbuf = None
        self.set_path(path)
        self.connect("draw", self.paint)

    def set_path(self, path):
        if image := load_pixbuf(path, 1500 if self.hero else 360, 850 if self.hero else 480):
            self.pixbuf = image
            self.queue_draw()

    def paint(self, _widget, cr):
        width, height = self.get_allocated_width(), self.get_allocated_height()
        cr.save()
        rounded(cr, width, height, 16 if self.hero else 9)
        cr.clip()
        cr.set_source_rgb(*dmon_theme.rgb("surface"))
        cr.paint()
        if self.pixbuf:
            imgw, imgh = self.pixbuf.get_width(), self.pixbuf.get_height()
            scale = max(width/imgw, height/imgh)
            cr.save()
            cr.translate((width-imgw*scale)/2, (height-imgh*scale)/2)
            cr.scale(scale, scale)
            Gdk.cairo_set_source_pixbuf(cr, self.pixbuf, 0, 0)
            cr.paint()
            cr.restore()
        else:
            shade = cairo.LinearGradient(0, 0, width, height)
            shade.add_color_stop_rgb(0, *dmon_theme.rgb("elevated"))
            shade.add_color_stop_rgb(1, *dmon_theme.rgb("bg0"))
            cr.set_source(shade)
            cr.paint()
            if self.symbol:
                center = width * .84 if self.hero else width / 2
                if self.hero:
                    glow = cairo.RadialGradient(center, height / 2, 4, center, height / 2, max(30, height * .75))
                    glow.add_color_stop_rgba(0, *dmon_theme.rgb("accent"), .24)
                    glow.add_color_stop_rgba(1, *dmon_theme.rgb("accent"), 0)
                    cr.set_source(glow)
                    cr.paint()
                x = center - self.symbol.get_width() / 2
                y = (height-self.symbol.get_height())/2
                Gdk.cairo_set_source_pixbuf(cr, self.symbol, x, y)
                cr.paint()
        if self.hero:
            shade = cairo.LinearGradient(0, 0, width, 0)
            solid = max(.34, min(.68, 230 / max(1, width)))
            blend = max(.58, min(.88, 340 / max(1, width)))
            for offset, opacity in ((0, .99), (solid, .93), (blend, .28), (1, .02)):
                shade.add_color_stop_rgba(offset, *dmon_theme.rgb("bg0"), opacity)
            cr.set_source(shade)
            cr.paint()
        cr.restore()
        if self.hero and width > 32 and height > 32:
            cr.translate(.5, .5)
            rounded(cr, width - 1, height - 1, 15)
            cr.set_source_rgba(*dmon_theme.rgb("accent"), .46)
            cr.set_line_width(1)
            cr.stroke()
        return False


class Progress(Gtk.DrawingArea):
    def __init__(self, fraction):
        super().__init__(height_request=5)
        self.set_fraction(fraction)
        self.connect("draw", self.paint)

    def set_fraction(self, fraction):
        self.fraction = max(0, min(1, fraction))
        self.get_accessible().set_name(f"{self.fraction:.0%} complete")
        self.queue_draw()

    def paint(self, _widget, cr):
        height = self.get_allocated_height()
        start, end = height / 2, self.get_allocated_width() - height / 2
        if end <= start:
            return False
        cr.set_line_width(height)
        cr.set_line_cap(cairo.LINE_CAP_ROUND)
        cr.set_source_rgb(*dmon_theme.rgb("border"))
        cr.move_to(start, start)
        cr.line_to(end, start)
        cr.stroke()
        if self.fraction:
            cr.set_source_rgb(*dmon_theme.rgb("accent"))
            cr.move_to(start, start)
            cr.line_to(start + (end - start) * self.fraction, start)
            cr.stroke()
        return False


class MetricTile(Gtk.Box):
    def __init__(self, caption):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        style(self, "metric-tile")
        push(self, text(caption, "muted", "metric-label"))
        self.value = push(self, text("—", "metric-value"))
        self.meter = push(self, Progress(0))
        self.detail = push(self, text("—", "muted", "metric-detail", width=14))
        self.get_accessible().set_name(caption)

    def update(self, fraction, detail):
        value = None if fraction is None else max(0, min(1, fraction))
        self.value.set_text("—" if value is None else f"{value:.0%}")
        self.detail.set_text(detail or "—")
        self.detail.set_tooltip_text(detail or None)
        self.meter.set_fraction(value or 0)
        if value is None:
            self.meter.get_accessible().set_name("Reading unavailable")


def empty_state(glyph, title, detail):
    line = style(row(12), "empty-state")
    graphic = style(icon(glyph, 19), "empty-icon")
    graphic.set_valign(Gtk.Align.CENTER)
    stack = col(3)
    stack.set_valign(Gtk.Align.CENTER)
    push(stack, text(title, "strong"))
    push(stack, text(detail, "muted", wrap=True))
    push(line, graphic)
    push(line, stack, True)
    return line


@dataclass(frozen=True)
class Game:
    key: str
    name: str
    status: str
    installed: bool = True
    kind: str = ""
    genre: str = ""
    cover: Path | None = None
    banner: Path | None = None
    app: Gio.AppInfo | None = None
    steam: library.SteamTitle | None = None
    command: str = ""
    store_id: str = ""
    local: library.LocalTitle | None = None
    description: str = ""


@dataclass(frozen=True)
class DownloadState:
    title: str
    status: str
    fraction: float | None = None
    detail: str = ""
    controls: str = ""


@dataclass
class EpicTransfer:
    title: str
    log: Path
    process: Path | None
    action: str = ""


class DownloadMeter(Gtk.Box):
    def __init__(self, state, compact=False):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=5)
        self.compact = compact
        self.label = push(self, text("", "muted", width=18) if compact else text("", "muted", wrap=True))
        self.progress = push(self, Progress(0))
        self.progress.set_no_show_all(True)
        self.update(state)

    def update(self, state):
        description = state.status
        if state.fraction is not None:
            percentage = f"{state.fraction:.0%}"
            description = f"{percentage} · {description}" if self.compact else f"{description}  ·  {percentage}"
        if state.detail and not self.compact:
            description += f"  ·  {state.detail}"
        self.label.set_text(description)
        self.progress.set_visible(state.fraction is not None)
        if state.fraction is not None:
            self.progress.set_fraction(state.fraction)


class GamingWindow(Gtk.ApplicationWindow):
    def __init__(self, application):
        super().__init__(application=application, title="Dmon Gaming Hub", default_width=1220, default_height=740)
        self.set_size_request(960, 580)
        self.set_icon_name("dmon-gaming")
        style(self, "gaming-window")
        self.state = library.LibraryState()
        self.devices = gaming.gpus()
        self.device = next((gpu for gpu in self.devices if not gpu.boot_vga), self.devices[0] if self.devices else None)
        self.telemetry = gaming.Telemetry()
        self.fan_control = gaming.hp_fan_control()
        self.fan_pending = False
        self.pkexec = shutil.which("pkexec")
        self.profile, self.profiles = gaming.profiles()
        self.boost_available = bool(shutil.which("gamemoderun"))
        self.hud_available = bool(shutil.which("mangohud"))
        self.discrete_available = bool(gaming.offload(self.devices))
        self.steam = shutil.which("steam")
        self.steam_handler = Gio.AppInfo.get_default_for_uri_scheme("steam")
        self.legendary = shutil.which("legendary")
        self.store_jobs = set()
        self.epic_launches = set()
        self.uninstalling = set()
        self.steam_metadata_attempted = set()
        self.installed_titles = {}
        self.epic_log_dir = stores.epic_log_dir()
        active_epic = stores.active_epic_installs(self.legendary, self.epic_log_dir)
        intents = stores.epic_download_intents(self.epic_log_dir)
        self.epic_downloads = {}
        cached_epic = self.cached_games("epic")
        for appid, (process, log) in active_epic.items():
            title, action = intents.get(appid, (cached_epic.get(appid, appid), ""))
            self.epic_downloads[appid] = EpicTransfer(title, log, process, action)
        for appid, (title, action) in intents.items():
            if appid in active_epic:
                continue
            log = self.epic_log_dir / f"{appid}.log"
            if action == "pause" and not stores.epic_install_completed(log):
                self.epic_downloads[appid] = EpicTransfer(title, log, None, "pause")
            else:
                self.clear_epic_intent(appid)
        self.download_states = {}
        self.preview_meters = {}
        self.epic_search_query = ""
        self.epic_search_results = []
        self.epic_search_pending = False
        self.epic_search_error = ""
        self.epic_search_revision = 0
        self.library_limit = 30
        self.steam_items = []
        self.download_samples = {}
        self.download_rates = {}
        self.active_page = "Home"
        self.detail_key = None
        self.detail_back = ("Library", 0)
        self.selected = None
        self.active_filter = "All Games"
        self.query = ""
        self.pending = False
        self.closed = False
        self.art_queue = Queue()
        self.art_workers_started = False
        self.art_waiting = {}
        self.art_unavailable = set()
        self.controller_names = []
        self.sources = []
        self.sway_restore = None

        self.provider = Gtk.CssProvider()
        self.load_theme()
        Gtk.StyleContext.add_provider_for_screen(self.get_screen(), self.provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.theme_monitor = self.monitor_theme()
        self.app_monitor = Gio.AppInfoMonitor.get()
        self.app_changed = self.app_monitor.connect("changed", self.refresh_clients)

        self.set_titlebar(self.make_header())
        shell = col(0)
        self.add(shell)
        body = row(0)
        push(shell, body, True)
        self.notice = Gtk.InfoBar(revealed=False, show_close_button=True)
        self.notice_label = text("", wrap=True)
        push(self.notice.get_content_area(), self.notice_label, True)
        self.notice.connect("response", lambda *_: self.notice.set_revealed(False))
        push(shell, self.notice)
        push(body, self.make_rail())
        self.page = style(col(10), "work-area")
        self.page_view = scroll(self.page)
        self.page_view.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        push(body, self.page_view, True)
        side = style(col(9), "dashboard-side")
        side_view = scroll(side)
        side_view.set_size_request(276, -1)
        push(body, side_view)
        performance = push(side, self.performance_panel())
        self.dashboard_top = Gtk.SizeGroup(mode=Gtk.SizeGroupMode.VERTICAL)
        self.dashboard_top.add_widget(performance)
        self.home_hero = None
        self.downloads_box = col(6)
        push(side, self.panel("Downloads", "folder-download-symbolic", self.downloads_box, "Downloads", sidebar=True))
        self.controller_box = col(4)
        push(side, self.panel("Controller", "input-gaming-symbolic", self.controller_box, sidebar=True))
        friends = col()
        push(friends, self.sidebar_status("Steam chat and invites"))
        push(side, self.panel("Friends & Party", "system-users-symbolic", friends, "Friends & Party", sidebar=True))
        self.refresh_download_views()
        self.refresh_library()
        self.refresh_metrics()
        self.refresh_hardware()
        self.refresh_profile()
        self.sources.extend((GLib.timeout_add_seconds(1, self.refresh_metrics),
                             GLib.timeout_add_seconds(2, self.poll_epic_downloads),
                             GLib.timeout_add_seconds(5, self.refresh_hardware),
                             GLib.timeout_add_seconds(8, self.refresh_profile)))
        self.connect("destroy", self.on_destroy)
        self.connect("key-press-event", self.key_press)

    def load_theme(self):
        dmon_theme.tokens.cache_clear()
        definitions = "\n".join(f"@define-color {key} {value};" for key, value in dmon_theme.tokens().items())
        self.provider.load_from_data((definitions + "\n" + (ASSETS / "dashboard.css").read_text()).encode())
        if hasattr(self, "header_logo"):
            self.apply_logo()
        self.queue_draw()

    def monitor_theme(self):
        try:
            monitor = Gio.File.new_for_path(str(dmon_theme.theme_dir())).monitor_directory(
                Gio.FileMonitorFlags.WATCH_MOVES, None)
            monitor.connect("changed", self.theme_changed)
            return monitor
        except GLib.Error:
            return None

    def theme_changed(self, _monitor, changed, other, _event):
        if any(file and file.get_basename() == "tokens.json" for file in (changed, other)):
            self.load_theme()

    def make_header(self):
        header = style(Gtk.HeaderBar(title="Dmon Gaming Hub"), "gaming-header")
        brand = row(10)
        self.header_logo = Gtk.Image.new_from_icon_name("input-gaming-symbolic", Gtk.IconSize.MENU)
        self.header_logo.set_pixel_size(24)
        self.apply_logo()
        push(brand, self.header_logo)
        push(brand, text("dmon", "brand"))
        push(brand, Gtk.Separator(orientation=Gtk.Orientation.VERTICAL))
        push(brand, text("Gaming Hub", "app-title"))
        header.pack_start(brand)
        self.search = Gtk.SearchEntry(placeholder_text="Search games")
        self.search.set_size_request(274, -1)
        self.search.get_accessible().set_name("Search your library")
        self.search.connect("search-changed", self.search_changed)
        search = style(row(6), "header-search")
        push(search, self.search, True)
        shortcut = style(text("Ctrl K", "muted"), "keycap")
        shortcut.set_valign(Gtk.Align.CENTER)
        push(search, shortcut)
        header.set_custom_title(search)
        actions = row(8)
        actions.set_valign(Gtk.Align.CENTER)
        group = style(row(0), "header-actions")
        self.header_profile = style(row(7), "header-profile")
        gauge = style(row(0), "profile-emblem")
        gauge.set_valign(Gtk.Align.CENTER)
        push(gauge, icon("power-gauge", 15), True)
        push(self.header_profile, gauge)
        self.header_status = push(self.header_profile, text("", "profile-label"))
        self.update_header_profile()
        push(group, self.header_profile)
        push(group, style(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL), "profile-divider"))
        self.header_settings = push(group, button("Settings", lambda: self.navigate("Settings"),
                                                   "tool-icon", "header-settings", glyph="emblem-system-symbolic"))
        push(actions, group)
        push(actions, self.window_controls())
        header.pack_end(actions)
        return header

    def update_header_profile(self):
        name = profile_name(self.profile)
        self.header_status.set_text(name)
        self.header_profile.set_tooltip_text(f"Active power profile · {name}" if self.profile else "Power profile unavailable")
        context = self.header_profile.get_style_context()
        if self.profile:
            context.remove_class("unavailable")
        else:
            context.add_class("unavailable")

    def window_controls(self):
        controls = style(Gtk.Box(spacing=2, homogeneous=True), "window-controls")
        for action, title, callback in (
            ("minimize", "Minimize", self.minimize_window),
            ("maximize", "Maximize", self.toggle_maximize),
            ("close", "Close", self.close),
        ):
            control = style(Gtk.Button(tooltip_text=title), "window-control", f"window-{action}")
            control.get_accessible().set_name(title)
            glyph = WindowGlyph(action)
            control.add(glyph)
            control.connect("clicked", lambda _button, callback=callback: callback())
            push(controls, control, True)
            if action == "maximize":
                self.maximize_control = control
                self.maximize_glyph = glyph
                self.connect("notify::is-maximized", self.sync_maximize_control)
        return controls

    def sync_maximize_control(self, *_):
        expanded = self.sway_restore is not None or self.is_maximized()
        label = "Restore window" if expanded else "Maximize"
        self.maximize_glyph.action = "restore" if expanded else "maximize"
        self.maximize_glyph.queue_draw()
        self.maximize_control.set_tooltip_text(label)
        self.maximize_control.get_accessible().set_name(label)

    def sway_views(self):
        if not os.environ.get("SWAYSOCK"):
            return []
        try:
            tree = json.loads(gaming.command_output("swaymsg", "-rt", "get_tree"))
        except ValueError:
            return []
        return gaming.sway_app_views(tree, APP_ID, os.getpid())

    def sway_view(self):
        return next((entry for entry in self.sway_views() if entry[0].get("name") == self.get_title()), None)

    def sway_window_command(self, view, action):
        try:
            replies = json.loads(gaming.command_output("swaymsg", "-r", f"[con_id={int(view['id'])}] {action}"))
        except (TypeError, ValueError, KeyError):
            return False
        accepted = bool(replies) and all(reply.get("success") for reply in replies)
        if not accepted:
            LOG.warning("Sway did not accept Gaming Hub window action %s", action.split(",", 1)[0])
        return accepted

    def minimize_window(self):
        result = self.sway_view()
        if not (result and self.sway_window_command(result[0], "move scratchpad")):
            self.iconify()
        self.get_application().set_backgrounded(True)

    def bring_to_current_workspace(self):
        views = self.sway_views()
        if not views:
            return
        main = next((entry for entry in views if entry[0].get("name") == self.get_title()), None)
        if main and main[1] and main[1].get("name") == "__i3_scratch":
            self.sway_window_command(main[0], "scratchpad show")
            views = self.sway_views()
        try:
            workspaces = json.loads(gaming.command_output("swaymsg", "-rt", "get_workspaces"))
        except ValueError:
            return
        current = next((workspace.get("name") for workspace in workspaces if workspace.get("focused")), None)
        if current is None:
            return
        moved = False
        for view, workspace, _ in views:
            if workspace and workspace.get("name") not in (current, "__i3_scratch"):
                if self.sway_window_command(view, f"move container to workspace {json.dumps(current, ensure_ascii=False)}"):
                    moved = True
        if moved:
            LOG.info("Moved Gaming Hub to the active workspace")

    def toggle_maximize(self):
        result = self.sway_view()
        if result:
            view, workspace, floating = result
            if self.sway_restore:
                if self.sway_window_command(view, self.sway_restore):
                    self.sway_restore = None
            elif floating and workspace:
                current, area = view["rect"], workspace["rect"]
                width, height = area["width"], area["height"]
                if self.sway_window_command(view, f"resize set {width} {height}, move position center"):
                    self.sway_restore = (f"resize set {current['width']} {current['height']}, "
                                         f"move absolute position {current['x']} {current['y']}")
            elif self.sway_window_command(view, "fullscreen enable"):
                self.sway_restore = "fullscreen disable"
            self.sync_maximize_control()
            return
        if self.is_maximized():
            self.unmaximize()
        else:
            self.maximize()

    def apply_logo(self):
        try:
            graphic = gaming.themed_logo(LOGO, dmon_theme.hex_("accent"))
        except (GLib.Error, ValueError):
            return
        self.set_icon(graphic)
        self.header_logo.set_from_pixbuf(graphic.scale_simple(34, 34, GdkPixbuf.InterpType.BILINEAR))

    def make_rail(self):
        rail = style(col(4), "rail")
        rail.set_size_request(160, -1)
        footer = style(col(6), "rail-footer")
        self.nav = {}
        for index, (name, glyph) in enumerate(PAGES):
            if index == 4:
                push(rail, style(Gtk.Separator(), "rail-divider"))
            nav = button(name, lambda name=name: self.navigate(name), "nav-link", glyph=glyph)
            style(nav.get_child().get_children()[0], "nav-icon")
            self.nav[name] = push(footer if name == "Settings" else rail, nav)
        host = gaming.read(Path("/sys/class/dmi/id/product_name"))
        if host:
            push(footer, style(Gtk.Separator(), "rail-divider"))
            machine = style(row(7), "rail-system")
            push(machine, icon("launch-gpu", 15))
            push(machine, text(host, "muted", wrap=True, width=15), True)
            push(footer, machine)
        rail.pack_end(footer, False, False, 0)
        return rail

    def panel(self, title, glyph, content, destination=None, *, action=None, sidebar=False):
        panel = style(col(7), "panel")
        head = style(row(8), "panel-head")
        if sidebar:
            push(head, style(self.icon_plate(glyph, 16), "sidebar-emblem"))
        else:
            push(head, style(icon(glyph), "section-icon"))
        push(head, text(title, "section"), True)
        if destination:
            push(head, button(f"Open {destination}", lambda: self.navigate(destination), "tool-icon",
                              glyph="go-next-symbolic"))
        if action is not None:
            push(head, action)
        push(panel, head)
        push(panel, content)
        return panel

    def page_heading(self, title):
        push(self.page, style(text(title), "page-heading"))

    def icon_plate(self, glyph, size=19):
        plate = style(col(0), "icon-plate")
        plate.set_valign(Gtk.Align.CENTER)
        push(plate, icon(glyph, size))
        return plate

    def sidebar_status(self, caption):
        line = style(row(7), "sidebar-status")
        dot = Gtk.Box(width_request=6, height_request=6, valign=Gtk.Align.CENTER)
        push(line, style(dot, "sidebar-status-dot"))
        push(line, text(caption, "muted", "small-copy", wrap=True), True)
        return line

    def control(self, panel, title, glyph, value):
        line = style(row(6), "control-row")
        push(line, style(icon(glyph, 15), "section-icon"))
        push(line, text(title), True)
        push(line, value)
        value.get_accessible().set_name(title)
        if isinstance(value, Gtk.ComboBox):
            value.set_size_request(121, -1)
        value.set_valign(Gtk.Align.CENTER)
        push(panel, line)

    def performance_panel(self):
        content = col(8)
        metrics = Gtk.Box(spacing=5, homogeneous=True)
        self.cpu, self.gpu, self.mem = (MetricTile(name) for name in ("CPU", "GPU", "RAM"))
        for tile in (self.cpu, self.gpu, self.mem):
            push(metrics, tile, True)
        push(content, metrics)
        controls = style(col(0), "performance-controls")
        push(content, controls)
        self.fps = Gtk.ComboBoxText()
        self.fps.append("0", "Uncapped")
        for fps in gaming.FPS_LIMITS:
            self.fps.append(str(fps), f"{fps} FPS")
        self.fps.set_active_id(str(self.state.data["options"].get("fps", 0)) if self.hud_available else "0")
        if self.fps.get_active() == -1:
            self.fps.set_active(0)
        self.fps.set_sensitive(self.hud_available)
        self.fps.set_tooltip_text("Applied on launch through MangoHud" if self.hud_available else "Requires MangoHud")
        self.fps.connect("changed", lambda *_: self.set_option("fps", int(self.fps.get_active_id() or 0)))
        self.control(controls, "FPS limit", "launch-overlay", self.fps)
        self.boost = Gtk.Switch(sensitive=self.boost_available)
        self.boost.set_active(self.boost_available and self.state.data["options"].get("boost") is True)
        self.boost.set_tooltip_text("Request GameMode on launch" if self.boost_available else "Requires Feral GameMode")
        self.boost.connect("notify::active", lambda *_: self.set_option("boost", self.boost.get_active()))
        self.control(controls, "GameMode", "input-gaming-symbolic", self.boost)

        self.profile_picker = Gtk.ComboBoxText()
        for profile in self.profiles:
            self.profile_picker.append(profile, profile_name(profile))
        if self.profile:
            self.profile_picker.set_active_id(self.profile)
        self.profile_picker.set_sensitive(bool(self.profiles))
        self.profile_picker.connect("changed", self.change_profile)
        self.control(controls, "Power profile", "power-gauge", self.profile_picker)

        self.fan_picker = Gtk.ComboBoxText()
        self.fan_picker.append("auto", "Auto")
        self.fan_picker.append("max", "Max")
        self.fan_picker.append("unknown", "Firmware managed")
        self.fan_picker.set_active_id(self.fan_mode())
        self.fan_picker.set_sensitive(self.can_set_fans())
        self.fan_picker.set_tooltip_text("Select the HP firmware fan mode. Changing it may require administrator authentication."
                                         if self.can_set_fans() else "Fan mode is managed by firmware")
        self.fan_picker.connect("changed", self.change_fan)
        self.control(controls, "Fans", "system-run-symbolic", self.fan_picker)
        self.performance_selectors = Gtk.SizeGroup(mode=Gtk.SizeGroupMode.HORIZONTAL)
        for selector in (self.fps, self.profile_picker, self.fan_picker):
            self.performance_selectors.add_widget(selector)
        fans = style(row(6), "fan-readings")
        push(fans, style(icon("system-run-symbolic", 12), "card-meta-icon"))
        self.fan_status = push(fans, text("", "muted", "small-copy", wrap=True), True)
        push(content, fans)
        return self.panel("Performance", "launch-overlay", content, "Settings", sidebar=True)

    def show_notice(self, message, error=False):
        self.notice_label.set_text(message)
        self.notice.set_message_type(Gtk.MessageType.ERROR if error else Gtk.MessageType.INFO)
        self.notice.set_revealed(True)

    def set_option(self, key, value):
        self.state.data["options"][key] = value
        self.save_state()

    def save_state(self):
        try:
            self.state.save()
        except OSError as error:
            self.show_notice(f"Could not save Gaming Hub settings. {error}", True)

    def fan_mode(self):
        mode = gaming.number(self.fan_control) if self.fan_control is not None else None
        return next((key for key, value in gaming.HP_FAN_MODES.items() if mode == value), "unknown")

    def can_set_fans(self):
        return self.fan_control is not None and (
            os.access(self.fan_control, os.W_OK) or bool(self.pkexec and Path("/usr/bin/tee").is_file())
        )

    def change_fan(self, widget):
        mode = widget.get_active_id()
        if mode not in gaming.HP_FAN_MODES or mode == self.fan_mode() or self.fan_pending:
            return
        try:
            payload = gaming.hp_fan_payload(self.fan_control, mode)
            if os.access(self.fan_control, os.W_OK):
                self.fan_control.write_text(payload)
            elif self.can_set_fans():
                self.fan_pending = True
                widget.set_sensitive(False)
                def finished(success, _out, error):
                    self.fan_pending = False
                    widget.set_sensitive(self.can_set_fans())
                    if not success:
                        self.show_notice(error or "Fan mode could not be changed.", True)
                    self.sync_fan()
                self.run_tool([self.pkexec, "/usr/bin/tee", "--", str(self.fan_control.resolve())], finished, payload)
        except (OSError, ValueError) as error:
            self.show_notice(f"Fan mode could not be changed. {error}", True)
        if not self.fan_pending:
            self.sync_fan()

    def sync_fan(self):
        if not self.fan_pending:
            self.fan_picker.handler_block_by_func(self.change_fan)
            self.fan_picker.set_active_id(self.fan_mode())
            self.fan_picker.handler_unblock_by_func(self.change_fan)
        fans = self.telemetry.fans()
        self.fan_status.set_text("  ·  ".join(f"Fan {i}  {value:,} RPM" for i, value in enumerate(fans, 1))
                                 if fans else "Fan RPM unavailable")

    def run_tool(self, argv, done, payload=None):
        flags = Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_PIPE
        if payload is not None:
            flags |= Gio.SubprocessFlags.STDIN_PIPE
        try:
            process = Gio.Subprocess.new(argv, flags)
        except GLib.Error as error:
            done(False, "", error.message)
            return

        def finished(child, result):
            if self.closed:
                return
            try:
                _, output, error = child.communicate_utf8_finish(result)
                done(child.get_successful(), (output or "").strip(), (error or "").strip())
            except GLib.Error as error:
                done(False, "", error.message)
        process.communicate_utf8_async(payload, None, finished)

    def change_profile(self, widget):
        selected = widget.get_active_id()
        if selected is None or self.profile == selected:
            return
        widget.set_sensitive(False)
        def finished(success, _out, error):
            widget.set_sensitive(True)
            if not success:
                self.show_notice(error or "Could not change the power profile.", True)
            self.refresh_profile()
        self.run_tool(["powerprofilesctl", "set", selected], finished)

    def refresh_profile(self):
        if self.profiles and self.profile_picker.get_sensitive():
            def finished(success, output, _error):
                if success and output in self.profiles:
                    self.profile = output
                    self.profile_picker.set_active_id(output)
                    self.update_header_profile()
            self.run_tool(["powerprofilesctl", "get"], finished)
        return GLib.SOURCE_CONTINUE

    def refresh_metrics(self):
        load, temp, memory = self.telemetry.snapshot()
        self.cpu.update(load, f"{temp:.0f} °C" if temp is not None else "")
        if memory:
            used, total = memory
            self.mem.update(used / total, f"{used / 2**20:.1f} / {total / 2**20:.1f} GiB")
        else:
            self.mem.update(None, "")
        return GLib.SOURCE_CONTINUE

    def refresh_hardware(self):
        self.scan_installed_games()
        if self.pending:
            return GLib.SOURCE_CONTINUE
        self.sync_fan()
        self.pending = True
        def gather():
            try:
                titles = library.steam_titles()
                controllers = connected_controllers()
                load, temp = self.device.metrics() if self.device else (None, None)
                state = self.device.state() if self.device else "No GPU"
            except (OSError, GLib.Error, ValueError):
                GLib.idle_add(self.hardware_finished, self.steam_items, self.controller_names, None, None, "Unavailable")
            else:
                GLib.idle_add(self.hardware_finished, titles, controllers, load, temp, state)
        Thread(target=gather, daemon=True).start()
        return GLib.SOURCE_CONTINUE

    def hardware_finished(self, titles, controllers, load, temp, gpu_state):
        if self.closed:
            return GLib.SOURCE_REMOVE
        self.pending = False
        self.gpu.update(load / 100 if load is not None else None,
                        f"{temp} °C" if temp is not None else gpu_state.split(" load")[0])
        now = monotonic()
        self.download_rates = {}
        new_samples = {}
        for item in titles:
            if item.downloading:
                previous_bytes, previous_time = self.download_samples.get(item.appid, (item.downloaded, now))
                if item.downloaded > previous_bytes and now > previous_time:
                    self.download_rates[item.appid] = (item.downloaded - previous_bytes) / (now - previous_time)
                new_samples[item.appid] = item.downloaded, now
        self.download_samples = new_samples
        if controllers != self.controller_names or not self.controller_box.get_children():
            self.controller_names = controllers
            self.draw_controllers()
            before = len(self.state.data["milestones"])
            self.state.unlock(controller=bool(controllers))
            if len(self.state.data["milestones"]) != before:
                self.save_state()
                if self.active_page in ("Home", "Achievements"):
                    self.draw_page()
        def library_entries(items):
            return [(item.appid, item.name, item.installed, item.downloading, item.last_played, item.size,
                     item.cover, item.banner, item.location)
                    for item in items]

        library_changed = library_entries(titles) != library_entries(self.steam_items)
        self.steam_items = titles
        self.refresh_download_views()
        if library_changed:
            self.refresh_library()
        return GLib.SOURCE_REMOVE

    def draw_controllers(self):
        clear(self.controller_box)
        if not self.controller_names:
            push(self.controller_box, self.sidebar_status("No controller connected"))
        for name, battery in self.controller_names:
            line = row()
            push(line, style(icon("input-gaming-symbolic", 25), "section-icon"))
            detail = col(3)
            push(detail, text(name, "strong", width=23))
            push(detail, text(f"Connected  ·  {battery}% battery" if battery is not None else "Connected", "good"))
            push(line, detail, True)
            push(self.controller_box, line)
        self.controller_box.show_all()

    def current_downloads(self):
        active = {}
        for appid, transfer in self.epic_downloads.items():
            percent = stores.epic_download_progress(transfer.log)
            if transfer.process is None:
                status, controls = "Paused", "paused"
            elif transfer.action:
                status = "Pausing…" if transfer.action == "pause" else "Cancelling…"
                controls = "waiting"
            else:
                status, controls = ("Preparing install" if percent is None else "Downloading"), "active"
            active[f"epic:{appid}"] = DownloadState(transfer.title, status,
                                                    percent / 100 if percent is not None else None,
                                                    "Epic Games", controls)
        for item in self.steam_items:
            if not item.downloading:
                continue
            downloading = item.downloaded < item.to_download
            done, total = (item.downloaded, item.to_download) if downloading else (item.staged, item.to_stage)
            verb = "Downloading" if downloading else "Installing"
            progress = f"{gib(done)} / {gib(total)}" if total else "Steam"
            speed = self.download_rates.get(item.appid)
            if downloading and speed:
                progress += f"  ·  {speed/2**20:.1f} MiB/s"
            active[f"steam:{item.appid}"] = DownloadState(item.name, verb, min(1, done / total) if total else None,
                                                         progress)
        return active

    def draw_downloads(self, box, limit=None):
        active = sorted(self.download_states.items(), key=lambda entry: entry[1].controls == "paused")
        shown = active[:limit]
        layout = ([(key, state.title, state.controls) for key, state in shown], len(active),
                  bool(self.steam or self.steam_handler), bool(self.legendary))
        if getattr(box, "download_layout", None) == layout:
            for key, state in shown:
                box.download_meters[key].update(state)
            return
        clear(box)
        box.download_layout = layout
        box.download_meters = {}
        if not active:
            message = ("No active game downloads." if self.steam or self.steam_handler or self.legendary
                       else "Connect Steam or Epic to manage downloads.")
            push(box, self.sidebar_status(message.removesuffix(".")) if limit is not None else text(message, "muted", wrap=True))
        for key, state in shown:
            line = style(col(5), "download-item")
            head = row(5)
            push(head, text(state.title, "strong", width=30), True)
            if key.startswith("epic:"):
                appid = key.partition(":")[2]
                self.draw_epic_download_controls(head, appid, state.controls, compact=limit is not None)
            push(line, head)
            box.download_meters[key] = push(line, DownloadMeter(state))
            push(box, line)
        if limit is not None and len(active) > limit:
            push(box, text(f"{len(active) - limit} more in Downloads", "muted"))
        if limit is None and (self.steam or self.steam_handler):
            push(box, button("Manage in Steam", lambda: self.steam_uri("steam://nav/downloads"),
                             glyph="folder-download-symbolic"))
        box.show_all()

    def draw_epic_download_controls(self, head, appid, controls, compact):
        if controls == "waiting":
            return
        classes = ("download-control", "tool-icon") if compact else ("download-control",)
        if controls == "paused":
            push(head, button("Resume", lambda: self.resume_epic(appid), *classes,
                              glyph="media-playback-start-symbolic"))
        else:
            push(head, button("Pause", lambda: self.stop_epic(appid, "pause"), *classes,
                              glyph="media-playback-pause-symbolic"))
        push(head, button("Cancel", lambda: self.confirm_cancel_epic(appid), *classes, "cancel-download",
                          glyph="window-close-symbolic"))

    def refresh_library(self):
        games = {}
        aliases = {}
        for item in self.steam_items:
            key = f"steam:{item.appid}"
            status = "Installed" if item.installed else "Downloading" if item.downloading else "Ready to install"
            games[key] = Game(key, item.name, status, installed=item.installed, kind="Steam",
                              cover=item.cover, banner=item.banner, steam=item, store_id=item.appid)
        for appid, title in self.cached_games("steam").items():
            key = f"steam:{appid}"
            games.setdefault(key, Game(key, title, "Ready to install", installed=False, kind="Steam", store_id=appid))
        epic = self.cached_games("epic")
        for appid, transfer in self.epic_downloads.items():
            epic.setdefault(appid, transfer.title)
        for appid, title in epic.items():
            key = f"epic:{appid}"
            status = "Installing" if appid in self.epic_downloads else "Ready to install"
            games[key] = Game(key, title, status, installed=False, kind="Epic Games", store_id=appid)
        for entry in self.installed_titles.values():
            store_id = entry.key.partition(":")[2] if entry.source == "Epic Games" else ""
            games[entry.key] = Game(entry.key, entry.name, "Installed", kind=entry.source,
                                    store_id=store_id, cover=entry.cover, local=entry,
                                    command=shlex.quote(str(entry.executable)) if entry.executable else "")
        for app in Gio.AppInfo.get_all():
            if not isinstance(app, GioUnix.DesktopAppInfo) or not app.should_show():
                continue
            appid = app.get_id()
            if not appid or appid == f"{APP_ID}.desktop":
                continue
            is_client = appid in CLIENTS
            cats = (app.get_categories() or "").split(";")
            genre = next((library.GENRES[value] for value in cats if value in library.GENRES), "")
            target = library.shortcut_game_key(app.get_commandline() or "")
            if not target and Path(app.get_executable() or ".").suffix.lower() == ".appimage":
                target = f"appimage:{app.get_executable()}"
            if target in games:
                game = games[target]
                aliases[appid] = target
                games[target] = replace(game, app=app, genre=game.genre or genre,
                                        description=game.description or app.get_description() or "")
                continue
            if not (is_client or "Game" in cats or genre or target):
                continue
            source = "Launcher" if is_client else "Flatpak" if app.get_string("X-Flatpak") else "System"
            games[appid] = Game(appid, app.get_display_name(), "Launcher" if is_client else "Installed",
                                installed=not is_client, kind=source, genre=genre, app=app,
                                description=app.get_description() or "")
        for key, saved in self.state.data["custom"].items():
            if not isinstance(saved, dict) or not isinstance(saved.get("name"), str) or not isinstance(saved.get("command"), str):
                continue
            cover = saved.get("cover")
            art = Path(cover).expanduser() if isinstance(cover, str) and cover else None
            games[key] = Game(key, saved["name"], "Local shortcut", kind="Custom", genre=str(saved.get("genre", "")),
                              cover=art, command=saved["command"])
        self.games = games
        self.game_aliases = aliases
        self.selected = aliases.get(self.selected, self.selected)
        self.detail_key = aliases.get(self.detail_key, self.detail_key)
        if self.selected not in games:
            ordered = self.ordered_games()
            self.selected = next((game.key for game in ordered if game.installed or game.store_id), None)
        if self.active_page in ("Home", "Library", "Game", "Downloads", "Achievements", "Epic Search"):
            self.draw_page()

    def refresh_clients(self, *_):
        self.steam = shutil.which("steam")
        self.steam_handler = Gio.AppInfo.get_default_for_uri_scheme("steam")
        self.legendary = shutil.which("legendary")
        self.refresh_library()
        if self.active_page == "Store":
            self.draw_page()

    def last_launches(self):
        dates = {game.key: game.steam.last_played for game in self.games.values() if game.steam}
        for entry in reversed(self.state.data["recent"]):
            if isinstance(entry, dict) and isinstance(entry.get("key"), str) and isinstance(entry.get("time"), int):
                key = self.game_aliases.get(entry["key"], entry["key"])
                dates[key] = max(dates.get(key, 0), entry["time"])
        return dates

    def canonical_favorites(self):
        return {self.game_aliases.get(key, key) for key in self.state.data["favorites"] if isinstance(key, str)}

    def ordered_games(self):
        recent = self.last_launches()
        return sorted(self.games.values(), key=lambda game: (not game.installed, -recent.get(game.key, 0), game.name.casefold()))

    def filter_games(self):
        games = self.ordered_games()
        recent = self.last_launches()
        mode = self.active_filter
        if mode == "Installed":
            games = [game for game in games if game.installed]
        elif mode == "Recent":
            games = [game for game in games if recent.get(game.key)]
        elif mode == "Favorites":
            favorites = self.canonical_favorites()
            games = [game for game in games if game.key in favorites]
        elif mode in self.library_sources():
            games = [game for game in games if game.kind == mode]
        elif mode != "All Games":
            games = [game for game in games if game.genre == mode]
        terms = self.query.casefold().split()
        return [game for game in games if all(term in f"{game.name} {game.kind} {game.genre}".casefold() for term in terms)]

    def library_sources(self):
        return sorted({game.kind for game in self.games.values() if game.kind != "Launcher"})

    def game_artwork(self, game, role, height, fallback=None, emblem=None):
        provider = {"Epic Games": "epic", "Steam": "steam"}.get(game.kind) if game else None
        local = getattr(game, role) if game else None
        lookup = (provider, game.store_id, role) if provider and game.store_id else None
        cached = game_art.cached_art(*lookup) if lookup and not local else None
        artwork = Artwork(local or cached or fallback, height, emblem=emblem, hero=role == "banner")
        if not lookup or local or cached or lookup in self.art_unavailable:
            return artwork
        if lookup in self.art_waiting:
            self.art_waiting[lookup].append(artwork)
            return artwork
        self.art_waiting[lookup] = [artwork]

        self.art_queue.put(lookup)
        if not self.art_workers_started:
            self.art_workers_started = True
            for _ in range(3):
                Thread(target=self.download_artwork, daemon=True).start()
        return artwork

    def download_artwork(self):
        while not self.closed:
            lookup = self.art_queue.get()
            if lookup is None or self.closed:
                return
            try:
                path = game_art.download_art(*lookup)
            except (OSError, ValueError):
                path = None
            GLib.idle_add(self.art_ready, lookup, path)

    def art_ready(self, lookup, path):
        awaiting = self.art_waiting.pop(lookup, [])
        if self.closed:
            return GLib.SOURCE_REMOVE
        if path is None:
            self.art_unavailable.add(lookup)
        else:
            for artwork in awaiting:
                if artwork.get_parent() is not None:
                    artwork.set_path(path)
        return GLib.SOURCE_REMOVE

    def make_hero(self, game=None, *, heading="", caption="", actions=(), details=False):
        hero = style(Gtk.Overlay(), "hero", *("detail-hero",) if details else ())
        emblem = self.game_emblem(game, size=84) if game else None
        height = 209 if details and self.game_downloading(game) else 200 if details else 223
        hero.add(self.game_artwork(game, "banner", height,
                                   fallback=game.cover if game else HERO, emblem=emblem))
        body = style(col(7), "hero-copy")
        body.set_halign(Gtk.Align.START)
        body.set_valign(Gtk.Align.CENTER)
        if game:
            badge = style(text(game.kind.upper(), "eyebrow"), "badge")
            badge.set_halign(Gtk.Align.START)
            push(body, badge)
        title = text(game.name if game else heading, "hero-title", wrap=True, width=24)
        title.set_lines(2)
        title.set_ellipsize(Pango.EllipsizeMode.END)
        push(body, title)
        if game:
            detail = [None if self.game_downloading(game) else game.status, game.genre]
            caption = "  ·  ".join(part for part in detail if part)
            primary = self.game_action(game)
            if details and game.kind == "Custom":
                secondary = ("Edit game", lambda: self.edit_game(game), "document-edit-symbolic")
            elif details:
                favorite = game.key in self.canonical_favorites()
                secondary = ("Remove Favorite" if favorite else "Favorite", lambda: self.favorite(game),
                             "starred-symbolic" if favorite else "non-starred-symbolic")
            else:
                secondary = ("Game details", lambda: self.select_game(game), "view-list-symbolic")
            actions = ((primary[0], lambda: self.launch_game(game), primary[1]), secondary)
        copy = text(caption, "muted", "hero-description", wrap=True, width=36)
        copy.set_size_request(242, -1)
        if caption:
            push(body, copy)
        if game and self.game_downloading(game):
            push(body, self.download_preview(game, compact=True))
        buttons = style(row(8), "hero-buttons")
        for index, (label, callback, glyph) in enumerate(actions):
            classes = ("primary",) if index == 0 else ()
            push(buttons, button(label, callback, *classes, glyph=glyph))
        push(body, buttons)
        hero.add_overlay(body)
        if game and not details and len([entry for entry in self.games.values() if entry.installed]) > 1:
            controls = style(row(4), "hero-control")
            controls.set_halign(Gtk.Align.END)
            controls.set_valign(Gtk.Align.END)
            push(controls, button("Previous game", lambda: self.cycle_game(-1), "tool-icon", glyph="go-previous-symbolic"))
            push(controls, button("Next game", lambda: self.cycle_game(1), "tool-icon", glyph="go-next-symbolic"))
            hero.add_overlay(controls)
        return hero

    def cycle_game(self, step):
        queue = [game.key for game in self.ordered_games() if game.installed]
        if queue:
            index = queue.index(self.selected) if self.selected in queue else 0
            self.selected = queue[(index+step) % len(queue)]
            self.draw_page()

    def make_library(self, compact):
        view = style(col(8), "panel", "library-panel")
        top = style(row(), "panel-head")
        push(top, style(icon("view-grid-symbolic"), "section-icon"))
        push(top, text("Game Library", "section"), True)
        providers = self.library_sources()
        if providers:
            selector = Gtk.ComboBoxText()
            selector.append("", "Source")
            for provider in providers:
                selector.append(provider, provider)
            selector.set_active_id(self.active_filter if self.active_filter in providers else "")
            selector.get_accessible().set_name("Filter by game source")
            selector.connect("changed", lambda widget: self.set_filter(widget.get_active_id() or "All Games"))
            push(top, selector)
        elif not compact:
            push(top, button("Connect stores", lambda: self.navigate("Store")))
        genres = sorted({game.genre for game in self.games.values() if game.genre})
        if genres:
            genre = Gtk.ComboBoxText()
            genre.append("", "Genre")
            for value in genres:
                genre.append(value, value)
            genre.set_active_id(self.active_filter if self.active_filter in genres else "")
            genre.get_accessible().set_name("Filter games by genre")
            genre.connect("changed", lambda widget: self.set_filter(widget.get_active_id() or "All Games"))
            push(top, genre)
        if self.games or not compact:
            push(top, button("Add Game", self.edit_game, glyph="list-add-symbolic"))
        push(view, top)
        chips = row(5)
        for value in ("All Games", "Installed", "Recent", "Favorites"):
            active = ("primary",) if self.active_filter == value else ()
            push(chips, button(value, lambda value=value: self.set_filter(value), "chip", *active))
        push(view, chips)
        if self.query:
            search_epic = button("Search Epic Store", lambda: self.start_epic_search(self.query),
                                 glyph="system-search-symbolic")
            search_epic.set_halign(Gtk.Align.START)
            push(view, search_epic)
        games = self.filter_games()
        if not games:
            message = "No matching games" if self.games else "Your library is empty"
            detail = ("Try another search or filter." if self.games else
                      "Add a local game or install one through Steam.")
            push(view, empty_state("view-grid-symbolic", message, detail))
            return view
        flow = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.NONE, homogeneous=True, row_spacing=8, column_spacing=8)
        flow.set_min_children_per_line(1)
        flow.set_max_children_per_line(6)
        flow.set_activate_on_single_click(False)
        shown = 6 if compact else self.library_limit
        for game in games[:shown]:
            flow.add(self.game_card(game))
        push(view, flow)
        if compact and len(games) > 6:
            push(view, button(f"View all {len(games)} games", lambda: self.navigate("Library")))
        elif not compact and len(games) > shown:
            push(view, button(f"Show more games · {shown} of {len(games)}", self.more_games))
        return view

    def more_games(self):
        value = self.page_view.get_vadjustment().get_value()
        self.library_limit += 30
        self.draw_page()
        def restore_scroll():
            self.page_view.get_vadjustment().set_value(value)
            return GLib.SOURCE_REMOVE
        GLib.idle_add(restore_scroll)
        self.resolve_visible_steam_titles()

    def set_filter(self, name):
        self.active_filter = name
        self.library_limit = 30
        self.draw_page()
        self.resolve_visible_steam_titles()

    def game_card(self, game):
        cover = style(Gtk.Overlay(), "cover-frame")
        if game.key == self.selected:
            style(cover, "featured")
        content = col(2)
        artwork = self.game_artwork(game, "cover", 86, emblem=self.game_emblem(game))
        push(content, artwork)
        info = style(col(3), "cover-label")
        push(info, text(game.name, "strong", width=15))
        if self.game_downloading(game):
            push(info, self.download_preview(game, compact=True))
        else:
            meta = row(5)
            glyph = "emblem-ok-symbolic" if game.installed else (
                "folder-download-symbolic" if game.store_id else "go-next-symbolic")
            indicator = style(icon(glyph, 12), "section-icon" if game.installed else "card-meta-icon")
            indicator.set_tooltip_text(game.status)
            push(meta, indicator)
            source = text(game.kind, "muted", "card-source", width=14)
            source.set_tooltip_text(game.status)
            push(meta, source, True)
            push(info, meta)
        push(content, info)
        tile = style(Gtk.Button(), "card-play")
        tile.set_tooltip_text(f"Open {game.name}")
        tile.get_accessible().set_name(f"Open {game.name}")
        tile.add(content)
        tile.connect("clicked", lambda *_: self.select_game(game))
        cover.add(tile)
        favored = game.key in self.canonical_favorites()
        star = button("Remove favorite" if favored else "Add favorite", lambda: self.favorite(game),
                      "favorite", *("marked",) if favored else (), glyph="starred-symbolic" if favored else "non-starred-symbolic")
        star.set_halign(Gtk.Align.END)
        star.set_valign(Gtk.Align.START)
        cover.add_overlay(star)
        if game.store_id and not game.installed and not self.game_downloading(game):
            install = button(f"Install {game.name}", lambda: self.launch_game(game), "tool-icon", "card-install",
                             glyph="folder-download-symbolic")
            install.set_halign(Gtk.Align.START)
            install.set_valign(Gtk.Align.START)
            cover.add_overlay(install)
        return cover

    def game_emblem(self, game, size=38):
        theme = Gtk.IconTheme.get_default()
        symbol = game.app.get_icon() if game.app else None
        if symbol:
            info = theme.lookup_by_gicon(symbol, size, Gtk.IconLookupFlags.FORCE_SIZE)
            if info:
                try:
                    return info.load_icon()
                except GLib.Error:
                    pass
        info = theme.lookup_icon("input-gaming-symbolic", size, Gtk.IconLookupFlags.FORCE_SIZE)
        if info:
            color = Gdk.RGBA()
            color.parse(dmon_theme.hex_("accent"))
            try:
                return info.load_symbolic(color, None, None, None)[0]
            except GLib.Error:
                pass
        return None

    def select_game(self, game):
        if game.kind == "Launcher":
            self.launch_game(game)
            return
        if self.active_page != "Game":
            self.detail_back = self.active_page, self.page_view.get_vadjustment().get_value()
        self.detail_key = game.key
        self.selected = game.key
        self.navigate("Game")

    def leave_game_page(self):
        page, position = self.detail_back
        self.navigate(page)
        def restore_scroll():
            self.page_view.get_vadjustment().set_value(position)
            return GLib.SOURCE_REMOVE
        GLib.idle_add(restore_scroll)

    def game_page(self):
        game = self.games.get(self.detail_key)
        if game is None:
            self.navigate("Library")
            return
        back = button(f"Back to {self.detail_back[0]}", self.leave_game_page, glyph="go-previous-symbolic")
        back.set_halign(Gtk.Align.START)
        push(self.page, back)
        push(self.page, self.make_hero(game, details=True))

        if self.fortnite_cloud_available(game):
            launch_info = style(row(10), "panel")
            push(launch_info, self.icon_plate("applications-games-symbolic"))
            copy = col(3)
            push(copy, text("Play Fortnite on Linux", "strong"))
            push(copy, text("Play in your browser with Xbox Cloud Gaming. Local play uses Epic’s Linux beta setup.",
                            "muted", wrap=True))
            push(launch_info, copy, True)
            if not game.installed or self.game_downloading(game):
                cloud = button("Play in browser", self.open_fortnite_cloud, glyph="web-browser-symbolic")
                cloud.set_valign(Gtk.Align.CENTER)
                push(launch_info, cloud)
            setup = button("Linux setup", lambda: self.open_uri(FORTNITE_LINUX), glyph="web-browser-symbolic")
            setup.set_valign(Gtk.Align.CENTER)
            push(launch_info, setup)
            push(self.page, launch_info)

        info = row(12)
        cover = self.game_artwork(game, "cover", 106, emblem=self.game_emblem(game))
        cover.set_size_request(80, 106)
        cover.set_valign(Gtk.Align.START)
        push(info, cover)
        content = col(5)
        metadata = game_art.epic_metadata(game.store_id) if game.kind == "Epic Games" else {}
        location = game.local.location if game.local else game.steam.location if game.steam else None
        size = game.local.size if game.local else game.steam.size if game.steam else 0
        last_launch = self.last_launches().get(game.key, 0)
        fields = [("Source", game.kind), ("Genre", game.genre), ("Developer", metadata.get("developer")),
                  ("Launcher", game.local.runner if game.local else None),
                  ("Version", game.local.version if game.local else None),
                  ("Size", gib(size) if size else None),
                  ("Location", str(location) if location else None),
                  ("App ID", game.app.get_string("X-Flatpak") if game.app else None),
                  ("Last played", datetime.fromtimestamp(last_launch).strftime("%b %d, %Y")
                   if 0 < last_launch < 4102444800 else None)]
        for caption, value in fields:
            if isinstance(value, str) and value.strip():
                field = style(row(8), "detail-row")
                title = text(caption, "muted")
                title.set_size_request(76, -1)
                push(field, title)
                detail = text(value, "strong", width=32)
                detail.set_tooltip_text(value)
                if caption == "Location":
                    detail.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
                    detail.set_selectable(True)
                push(field, detail, True)
                push(content, field)
        desc = metadata.get("description") or (game.local.description if game.local else "") or game.description
        if isinstance(desc, str) and desc.strip() and desc.strip().casefold() != game.name.casefold():
            push(content, text(desc.strip()[:1600], "muted", wrap=True))
        push(info, content, True)
        action = self.uninstall_button(game)
        push(self.page, self.panel("About this game", "view-list-symbolic", info, action=action))

    def uninstall_kind(self, game):
        if not game.installed or self.game_downloading(game):
            return None
        if game.local and game.local.runner == "Heroic":
            return "Heroic"
        if game.kind == "Lutris":
            return "Lutris"
        if game.kind == "Steam" and stores.STEAM_APP.fullmatch(game.store_id):
            return "Steam"
        if game.kind == "Epic Games" and game.local and game.local.runner == "Legendary":
            return "Legendary"
        if game.kind == "Flatpak" and game.app:
            appid = game.app.get_string("X-Flatpak") or ""
            if stores.FLATPAK_APP.fullmatch(appid):
                return "Flatpak"
        if game.kind == "Portable" and game.local and game.local.executable:
            return "Portable"
        return None

    def uninstall_button(self, game):
        kind = self.uninstall_kind(game)
        if not kind:
            if (game.kind == "Epic Games" and not game.installed and not self.game_downloading(game)
                    and library.legendary_leftovers(self.legendary_config(), self.epic_log_dir, game.store_id)):
                return button("Clean leftovers", lambda: self.confirm_epic_cleanup(game),
                              "cancel-download", glyph="user-trash-symbolic")
            return None
        labels = {
            "Steam": "Uninstall in Steam",
            "Heroic": "Manage in Heroic",
            "Lutris": "Manage in Lutris",
            "Portable": "Move to Trash",
        }
        label = "Uninstalling…" if game.key in self.uninstalling else labels.get(kind, "Uninstall")
        action = button(label, lambda: self.confirm_uninstall(game), "cancel-download", glyph="user-trash-symbolic")
        action.set_sensitive(game.key not in self.uninstalling and game.key not in self.epic_launches)
        return action

    def uninstall_target(self, game, kind):
        if kind == "Flatpak":
            return game.app.get_string("X-Flatpak")
        if kind == "Portable":
            return game.local.executable
        if kind == "Legendary":
            return game.store_id, game.local.location
        return game.store_id

    def confirm_uninstall(self, game):
        current = self.games.get(game.key)
        if current is None or game.key in self.uninstalling or game.key in self.epic_launches:
            return
        kind = self.uninstall_kind(current)
        if not kind:
            return
        game = current
        target = self.uninstall_target(game, kind)
        if kind in ("Heroic", "Lutris"):
            self.open_uninstall_manager(kind)
            return
        description = {
            "Legendary": "This removes the installed files and cached installation data. You can reinstall from your Epic library.",
            "Steam": "Steam will open its uninstall dialog for this game.",
            "Flatpak": "This removes the Flatpak app and keeps its app data.",
            "Portable": "Only the AppImage will move to the Trash.",
        }[kind]
        label = "Move to Trash" if kind == "Portable" else "Open Steam" if kind == "Steam" else "Uninstall"
        dialog = Gtk.MessageDialog(transient_for=self, modal=True, message_type=Gtk.MessageType.QUESTION,
                                   text=f"{'Move to Trash' if kind == 'Portable' else 'Uninstall'} {game.name}?")
        style(dialog, "gaming-window")
        dialog.format_secondary_text(description)
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        confirm = dialog.add_button(label, Gtk.ResponseType.ACCEPT)
        style(confirm, "cancel-download")
        dialog.set_default_response(Gtk.ResponseType.CANCEL)
        response = dialog.run()
        dialog.destroy()
        if response != Gtk.ResponseType.ACCEPT:
            return
        current = self.games.get(game.key)
        if current is None or self.uninstall_kind(current) != kind or self.uninstall_target(current, kind) != target:
            self.show_notice("The game’s installation changed. Check its details and try again.", True)
            return
        self.uninstall_game(current, kind)

    def confirm_epic_cleanup(self, game):
        dialog = Gtk.MessageDialog(transient_for=self, modal=True, message_type=Gtk.MessageType.QUESTION,
                                   text=f"Remove leftover installation files for {game.name}?")
        style(dialog, "gaming-window")
        dialog.format_secondary_text("This clears cached manifests, resume data and logs. Saved games and library artwork are kept.")
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        style(dialog.add_button("Clean leftovers", Gtk.ResponseType.ACCEPT), "cancel-download")
        dialog.set_default_response(Gtk.ResponseType.CANCEL)
        response = dialog.run()
        dialog.destroy()
        if response != Gtk.ResponseType.ACCEPT:
            return
        if game.store_id in self.epic_downloads:
            self.show_notice("Finish or cancel the download before clearing its leftover files.", True)
            return
        try:
            library.clean_legendary_leftovers(self.legendary_config(), self.epic_log_dir, game.store_id)
        except (OSError, ValueError) as error:
            self.show_notice(f"Could not clean up {game.name}. {error}", True)
            return
        self.draw_page()
        self.show_notice(f"Cleared leftover installation files for {game.name}.")

    def open_uninstall_manager(self, kind):
        desktop_ids, executable = {
            "Heroic": (("com.heroicgameslauncher.hgl.desktop", "heroic.desktop"), "heroic"),
            "Lutris": (("net.lutris.Lutris.desktop", "lutris.desktop"), "lutris"),
        }[kind]
        try:
            for appid in desktop_ids:
                if app := GioUnix.DesktopAppInfo.new(appid):
                    app.launch([], self.app_context())
                    self.show_notice(f"Use the game’s uninstall action in {kind}.")
                    return
            if path := shutil.which(executable):
                Gio.Subprocess.new([path], Gio.SubprocessFlags.NONE)
                self.show_notice(f"Use the game’s uninstall action in {kind}.")
                return
        except GLib.Error as error:
            self.show_notice(error.message, True)
            return
        self.show_notice(f"Open {kind} to uninstall this game.", True)

    def uninstall_game(self, game, kind):
        if kind == "Steam":
            self.steam_uri(f"steam://uninstall/{game.store_id}")
            return
        if kind == "Portable":
            executable = game.local.executable
            if not executable.is_file():
                self.show_notice("The AppImage is no longer at its original location.", True)
                self.scan_installed_games()
                return
            try:
                Gio.File.new_for_path(str(executable)).trash(None)
            except GLib.Error as error:
                self.show_notice(error.message, True)
                return
            self.show_notice(f"Moved {game.name} to the Trash.")
            self.scan_installed_games()
            return
        try:
            if kind == "Legendary":
                if not self.registered_epic_game(game.store_id, game.local.location):
                    raise ValueError("The Epic installation moved or was already removed.")
                argv = stores.epic_uninstall_command(self.legendary, game.store_id)
            else:
                argv = stores.flatpak_uninstall_command(shutil.which("flatpak"), game.app.get_string("X-Flatpak") or "")
        except ValueError as error:
            self.show_notice(str(error), True)
            self.scan_installed_games()
            return
        self.uninstalling.add(game.key)
        self.draw_page()
        self.show_notice(f"Uninstalling {game.name}…")

        def finished(success, _output, error):
            self.uninstalling.discard(game.key)
            lines = [line.strip() for line in error.splitlines() if line.strip()]
            failure = next((line for line in reversed(lines) if any(
                level in line for level in ("ERROR:", "WARNING: Removing game failed", "CRITICAL:"))), "")
            if kind == "Legendary":
                success = success and self.registered_epic_game(game.store_id) is False and not failure
            if success:
                if kind == "Legendary":
                    try:
                        library.clean_legendary_leftovers(self.legendary_config(), self.epic_log_dir, game.store_id)
                    except (OSError, ValueError) as cleanup_error:
                        self.show_notice(f"Uninstalled {game.name}. Some cached files remain. {cleanup_error}", True)
                    else:
                        self.show_notice(f"Uninstalled {game.name} and cleared its installation cache.")
                else:
                    self.show_notice(f"Uninstalled {game.name}.")
            else:
                reason = failure or (lines[-1] if not success and kind != "Legendary" and lines else "")
                message = f"Could not finish uninstalling {game.name}."
                self.show_notice(f"{message} {reason}" if reason else message, True)
            self.rescan_after_uninstall()

        self.run_tool(argv, finished)

    def legendary_config(self):
        home = Path.home()
        config = Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config")
        root, _ = next(library.legendary_configs(home, config))
        return root

    def registered_epic_game(self, appid, location=None):
        rows = library.manifest(self.legendary_config() / "installed.json")
        if not isinstance(rows, dict):
            return None
        entry = rows.get(appid)
        if not isinstance(entry, dict) or entry.get("is_dlc"):
            return False
        path = entry.get("install_path")
        return location is None or (isinstance(path, str) and Path(path) == location)

    def rescan_after_uninstall(self):
        self.refresh_clients()
        self.refresh_hardware()

    def favorite(self, game):
        try:
            favorites = self.state.data["favorites"]
            existing = [key for key in favorites
                        if isinstance(key, str) and self.game_aliases.get(key, key) == game.key]
            if existing:
                self.state.data["favorites"] = [key for key in favorites if key not in existing]
                self.state.save()
            else:
                self.state.toggle_favorite(game.key)
        except OSError as error:
            self.show_notice(f"Could not save the favorite. {error}", True)
        self.draw_page()

    def search_changed(self, _entry):
        self.query = self.search.get_text().strip()
        self.library_limit = 30
        if self.query:
            self.active_filter = "All Games"
            self.navigate("Library")
        elif self.active_page == "Library":
            self.draw_page()

    def navigate(self, page):
        self.active_page = page
        self.draw_page()
        self.page_view.get_vadjustment().set_value(0)
        self.resolve_visible_steam_titles()

    def draw_page(self):
        selected_page = self.detail_back[0] if self.active_page == "Game" else self.active_page
        if selected_page == "Epic Search":
            selected_page = "Store"
        settings = self.header_settings.get_style_context()
        if selected_page == "Settings":
            settings.add_class("current")
        else:
            settings.remove_class("current")
        for title, nav in self.nav.items():
            context = nav.get_style_context()
            if title == selected_page:
                context.add_class("current")
            else:
                context.remove_class("current")
        if self.home_hero is not None:
            self.dashboard_top.remove_widget(self.home_hero)
            self.home_hero = None
        clear(self.page)
        self.preview_meters = {}
        draw = {
            "Home": self.home, "Library": self.library_page, "Game": self.game_page, "Store": self.store_page,
            "Epic Search": self.epic_search_page,
            "Game Pass": self.cloud_page, "Achievements": self.achievements_page,
            "Friends & Party": self.friends_page, "Downloads": self.downloads_page, "Settings": self.settings_page,
        }
        draw[self.active_page]()
        self.page.show_all()

    def home(self):
        game = self.games.get(self.selected)
        self.home_hero = push(self.page, self.make_hero(
            game, heading="Ready to play", caption="Add a game to your library or find something new to play.",
            actions=(("Add Game", self.edit_game, "list-add-symbolic"),
                     ("Connect Stores", lambda: self.navigate("Store"), "system-software-install-symbolic")),
        ))
        self.dashboard_top.add_widget(self.home_hero)
        push(self.page, self.make_library(compact=True))
        bottom = Gtk.Box(spacing=14, homogeneous=True)
        push(bottom, self.panel("Recent Activity", "document-open-recent-symbolic", self.activity()), True)
        push(bottom, self.panel("Achievements", "emblem-favorite-symbolic", self.achievements(compact=True), "Achievements"), True)
        push(self.page, bottom)

    def library_page(self):
        push(self.page, self.make_library(compact=False))

    def activity(self):
        content = col(7)
        recent = self.state.data["recent"]
        for item in recent[:3]:
            if not isinstance(item, dict) or not isinstance(item.get("name"), str):
                continue
            line = row(6)
            push(line, style(icon("media-playback-start-symbolic"), "section-icon"))
            detail = col(2)
            push(detail, text(f"Launched {item['name']}", "strong", width=21))
            stamp = item.get("time")
            if isinstance(stamp, int) and 0 < stamp < 4102444800:
                push(detail, text(datetime.fromtimestamp(stamp).strftime("%b %d · %H:%M"), "muted"))
            push(line, detail, True)
            push(content, line)
        if not content.get_children():
            push(content, empty_state("document-open-recent-symbolic", "No recent launches",
                                      "Games you launch from Dmon appear here."))
        return content

    def achievements(self, compact):
        content = col(8)
        unlocked = set(name for name in self.state.data["milestones"] if isinstance(name, str))
        count = sum(name in unlocked for name, _, _ in library.ACHIEVEMENTS)
        total = len(library.ACHIEVEMENTS)
        progress = col(6)
        if compact:
            push(progress, text(f"{count} of {total} unlocked", "muted"))
        else:
            header = row(8)
            push(header, text("Dmon milestones", "section"), True)
            push(header, text(f"{count} / {total} unlocked", "good", "achievement-count"))
            push(progress, header)
        push(progress, Progress(count / total))
        if compact:
            push(content, progress)
        else:
            summary = style(row(13), "achievement-summary")
            push(summary, style(self.icon_plate("emblem-favorite-symbolic", 26), "summary-emblem"))
            progress.set_valign(Gtk.Align.CENTER)
            push(summary, progress, True)
            push(content, summary)
        tiles = Gtk.Grid(column_spacing=8, row_spacing=8, column_homogeneous=True, row_homogeneous=True)
        for index, (name, description, glyph) in enumerate(library.ACHIEVEMENTS):
            earned = name in unlocked
            line = style(row(9), "milestone" if compact else "achievement-tile")
            if earned:
                style(line, "earned")
            if compact:
                line.set_tooltip_text(description)
                push(line, style(icon(glyph, 15), "achievement-unlocked" if earned else "card-meta-icon"))
                push(line, text(name, "good" if earned else "muted", width=16), True)
            else:
                push(line, self.icon_plate(glyph))
                detail = col(3)
                detail.set_valign(Gtk.Align.CENTER)
                push(detail, text(name, "strong", wrap=True))
                push(detail, text(description, "muted", "small-copy", wrap=True))
                push(detail, text("Unlocked" if earned else "Locked", "good" if earned else "muted", "achievement-state"))
                push(line, detail, True)
            tiles.attach(line, index % 2, index // 2, 1, 1)
        push(content, tiles)
        return content

    def achievements_page(self):
        self.page_heading("Achievements")
        push(self.page, self.achievements(compact=False))
        steam = style(row(11), "panel", "steam-achievements")
        push(steam, self.icon_plate("applications-games-symbolic"))
        detail = col(3)
        push(detail, text("Steam achievements", "section"))
        push(detail, text("View game activity on your Steam profile.", "muted", "small-copy", wrap=True))
        push(steam, detail, True)
        action = button("Open Steam profile", lambda: self.open_uri("https://steamcommunity.com/my/games/"),
                        glyph="web-browser-symbolic")
        action.set_valign(Gtk.Align.CENTER)
        push(steam, action)
        push(self.page, steam)

    def store_entry(self, provider):
        entry = self.state.data["stores"].get(provider, {})
        return entry if isinstance(entry, dict) else {}

    def cached_games(self, provider):
        pattern = stores.STEAM_APP if provider == "steam" else stores.EPIC_APP
        return stores.clean_games(self.store_entry(provider).get("games"), pattern)

    def store_accounts_panel(self):
        content = col(12)
        for provider, title, glyph in (
            ("steam", "Steam", "steam"),
            ("epic", "Epic Games", "applications-games-symbolic"),
        ):
            card = style(col(10), "store-account")
            head = row(10)
            if not Gtk.IconTheme.get_default().has_icon(glyph):
                glyph = "applications-games-symbolic"
            push(head, style(icon(glyph, 24), "provider-icon"))
            identity = col(3)
            push(identity, text(title, "section"))
            saved = self.store_entry(provider)
            synced = "games" in saved
            if synced:
                count = len(self.cached_games(provider))
                detail = f"{count} game{'s' if count != 1 else ''} in your Dmon library"
            elif provider == "steam":
                detail = "Bring your owned games over from your signed-in Firefox session."
            else:
                detail = "Sign in through Epic to download and manage your games."
            push(identity, text(detail, "muted", wrap=True))
            push(head, identity, True)
            client = (self.steam or self.steam_handler) if provider == "steam" else self.legendary
            badge = style(text("Client ready" if client else "Client needed", "muted"), "provider-badge")
            badge.set_valign(Gtk.Align.CENTER)
            push(head, badge)
            push(card, head)
            controls = row(6)
            if provider == "steam":
                push(controls, button("Import from Firefox", self.steam_browser_import, "primary"))
                push(controls, button("Use API Key", self.steam_connect))
                if not (self.steam or self.steam_handler):
                    push(controls, button("Get Steam", self.open_steam_setup))
            elif self.legendary:
                push(controls, button("Sign In", self.epic_sign_in, "primary"))
                push(controls, button("Sync Library", self.sync_epic))
            else:
                push(controls, button("Set Up Legendary", lambda: self.open_uri(stores.LEGENDARY_SETUP), "primary"))
                push(controls, button("Detect", self.detect_legendary))
            if synced:
                push(controls, button(f"Forget {title} library", lambda provider=provider: self.forget_store(provider),
                                      "tool-icon", glyph="edit-clear-symbolic"))
            push(card, controls)
            push(content, card)
        return content

    def open_steam_setup(self):
        url = "https://flathub.org/apps/com.valvesoftware.Steam" if shutil.which("flatpak") else f"{STORE}about/"
        self.open_uri(url)

    def detect_legendary(self):
        self.legendary = shutil.which("legendary")
        if self.legendary:
            self.draw_page()
            self.show_notice("Legendary is ready. Sign in to Epic Games.")
            self.scan_installed_games()
        else:
            self.show_notice("Legendary is still unavailable in your executable path.", True)

    def forget_store(self, provider):
        if provider in self.store_jobs:
            self.show_notice("Wait for the library sync to finish.")
            return
        self.state.data["stores"].pop(provider, None)
        self.save_state()
        self.refresh_library()
        if self.active_page == "Store":
            self.draw_page()

    def open_steam_browser_library(self):
        firefox = shutil.which("firefox")
        if firefox:
            try:
                Gio.Subprocess.new([firefox, "--new-tab", stores.STEAM_BROWSER_LIBRARY], Gio.SubprocessFlags.NONE)
                return
            except GLib.Error:
                pass
        self.open_uri(stores.STEAM_BROWSER_LIBRARY)

    def steam_browser_import(self):
        if "steam" in self.store_jobs:
            self.show_notice("Steam library sync is already running.")
            return
        dialog = Gtk.Dialog(title="Import Steam Library", transient_for=self, modal=True)
        style(dialog, "gaming-window")
        dialog.set_default_size(485, -1)
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        dialog.add_button("Choose JSON File", Gtk.ResponseType.OK)
        content = dialog.get_content_area()
        content.set_border_width(16)
        content.set_spacing(12)
        push(content, text("Save your Steam library from Firefox", "section"))
        push(content, text("Open the Steam page below while signed in. Use Firefox’s Save button or Ctrl+S to save the JSON, then choose that file here.",
                           "muted", wrap=True))
        push(content, button("Open Library Data in Firefox", self.open_steam_browser_library, "primary",
                             glyph="web-browser-symbolic"))
        push(content, text("Dmon imports owned game IDs and looks up their names with Steam.", "muted", wrap=True))
        content.show_all()
        response = dialog.run()
        dialog.destroy()
        if response != Gtk.ResponseType.OK:
            return
        picker = Gtk.FileChooserNative.new("Choose Steam Library JSON", self, Gtk.FileChooserAction.OPEN,
                                          "Import", "Cancel")
        downloads = GLib.get_user_special_dir(GLib.UserDirectory.DIRECTORY_DOWNLOAD)
        if downloads:
            picker.set_current_folder(downloads)
        response = picker.run()
        filename = picker.get_filename()
        picker.destroy()
        if response != Gtk.ResponseType.ACCEPT or not filename:
            return
        def imported(ids):
            known = self.cached_games("steam")
            games = {appid: known.get(appid, stores.steam_placeholder(appid)) for appid in ids}
            self.steam_metadata_attempted.clear()
            self.store_synced("steam", games, source="firefox")
        self.store_job("steam", lambda: stores.browser_steam_library(Path(filename)), imported)

    def resolve_visible_steam_titles(self):
        if self.active_page != "Library" or "steam-titles" in self.store_jobs:
            return
        entry = self.store_entry("steam")
        if entry.get("source") != "firefox":
            return
        visible = self.filter_games()[:self.library_limit]
        todo = [game.store_id for game in visible if game.kind == "Steam" and
                game.name == stores.steam_placeholder(game.store_id) and
                game.store_id not in self.steam_metadata_attempted][:18]
        if not todo:
            return
        self.steam_metadata_attempted.update(todo)

        def done(names):
            if self.store_entry("steam") is not entry:
                return
            if names:
                entry["games"].update(names)
                self.save_state()
                self.refresh_library()
            self.resolve_visible_steam_titles()
        self.store_job("steam-titles", lambda: stores.steam_public_titles(todo), done, quiet=True)

    def steam_connect(self):
        if "steam" in self.store_jobs:
            self.show_notice("Steam library sync is already running.")
            return
        dialog = Gtk.Dialog(title="Connect Steam", transient_for=self, modal=True)
        style(dialog, "gaming-window")
        dialog.set_default_size(460, -1)
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        dialog.add_button("Sync Library", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        content = dialog.get_content_area()
        content.set_border_width(14)
        content.set_spacing(8)
        saved_id = self.store_entry("steam").get("steamid", "")
        steamid = Gtk.Entry(text=saved_id if isinstance(saved_id, str) else "", input_purpose=Gtk.InputPurpose.DIGITS)
        secret = Gtk.Entry(visibility=False, activates_default=True, input_purpose=Gtk.InputPurpose.PASSWORD)
        steamid.get_accessible().set_name("SteamID64")
        secret.get_accessible().set_name("Steam Web API key")
        for caption, widget in (("SteamID64", steamid), ("Steam Web API key", secret)):
            push(content, text(caption, "strong"))
            push(content, widget)
        push(content, text("Your key is sent to Steam for this sync and is never saved by Dmon.", "muted", wrap=True))
        links = row(6)
        push(links, button("Steam account details", lambda: self.open_uri(f"{STORE}account/")))
        push(links, button("Open Steam API key page", lambda: self.open_uri(stores.STEAM_KEY_PAGE)))
        push(content, links)
        content.show_all()
        response = dialog.run()
        account, key = steamid.get_text().strip(), secret.get_text().strip()
        secret.set_text("")
        dialog.destroy()
        if response == Gtk.ResponseType.OK:
            self.store_job("steam", lambda: stores.owned_steam_library(account, key),
                           lambda games: self.store_synced("steam", games, steamid=account))

    def epic_sign_in(self):
        if not self.legendary:
            self.show_notice("Install Legendary to sign in to Epic Games.", True)
            return
        terminal = shutil.which("kitty") or shutil.which("foot")
        if not terminal:
            self.show_notice("Open a terminal and run legendary auth, then return here to sync.", True)
            return
        try:
            Gio.Subprocess.new([terminal, "--hold", self.legendary, "auth"], Gio.SubprocessFlags.NONE)
            self.show_notice("Finish Epic sign-in in the terminal, then choose Sync Library.")
        except GLib.Error:
            self.show_notice("Could not open the Epic sign-in terminal.", True)

    def sync_epic(self):
        self.store_job("epic", lambda: stores.epic_owned(self.legendary), lambda games: self.store_synced("epic", games))

    def scan_installed_games(self):
        def done(games):
            if games != self.installed_titles:
                self.installed_titles = games
                self.refresh_library()
        self.store_job("installed-games", library.installed_titles, done, quiet=True)

    def store_job(self, name, fetch, done, quiet=False):
        if name in self.store_jobs:
            if not quiet:
                self.show_notice("Library sync is already running.")
            return
        self.store_jobs.add(name)
        if not quiet:
            self.show_notice("Syncing your owned games…")

        def finish(data, error):
            self.store_jobs.discard(name)
            if not self.closed:
                if error:
                    if not quiet:
                        self.show_notice(error, True)
                else:
                    done(data)
            return GLib.SOURCE_REMOVE

        def worker():
            try:
                GLib.idle_add(finish, fetch(), "")
            except ValueError as error:
                GLib.idle_add(finish, None, str(error))
        Thread(target=worker, daemon=True).start()

    def store_synced(self, provider, games, **details):
        self.state.data["stores"][provider] = {"games": games, **details}
        self.save_state()
        self.query = ""
        self.search.set_text("")
        self.library_limit = 30
        self.active_filter = "Steam" if provider == "steam" else "Epic Games"
        self.active_page = "Library"
        self.refresh_library()
        self.page_view.get_vadjustment().set_value(0)
        self.show_notice(f"Imported {len(games)} {self.active_filter} titles." if details.get("source") == "firefox"
                         else f"Synced {len(games)} {self.active_filter} titles.")
        self.resolve_visible_steam_titles()
        if provider == "epic":
            self.scan_installed_games()

    def store_page(self):
        intro = style(col(4), "store-intro")
        push(intro, text("Game Stores", "store-title"))
        push(intro, text("Connect your libraries to see the games you own in Dmon.", "muted", wrap=True))
        push(self.page, intro)
        push(self.page, self.panel("Epic Games Store", "system-search-symbolic", self.epic_search_field()))
        push(self.page, self.store_accounts_panel())
        content = col(8)
        search = Gtk.SearchEntry(placeholder_text="Search the Steam Store")
        search.get_accessible().set_name("Search the Steam Store")
        def search_steam():
            term = search.get_text().strip()
            if term:
                self.open_uri(f"{STORE}search/?" + urlencode({"term": term}))
            else:
                search.grab_focus()
        search.connect("activate", lambda *_: search_steam())
        line = row()
        push(line, search, True)
        push(line, button("Search Steam", search_steam))
        push(content, line)
        links = Gtk.Box(spacing=6, homogeneous=True)
        for title, url in (("Steam", STORE), ("Epic", "https://store.epicgames.com/"),
                           ("GOG", "https://www.gog.com/"), ("itch.io", "https://itch.io/games")):
            push(links, button(title, lambda url=url: self.open_uri(url)), True)
        push(content, links)
        push(self.page, self.panel("Browse Stores", "system-software-install-symbolic", content))

    def epic_search_field(self):
        line = row()
        entry = Gtk.SearchEntry(placeholder_text="Search Epic Games")
        entry.set_max_length(120)
        entry.get_accessible().set_name("Search Epic Games Store")
        entry.set_text(self.epic_search_query)
        entry.connect("activate", lambda *_: self.start_epic_search(entry.get_text()))
        push(line, entry, True)
        push(line, button("Search Epic", lambda: self.start_epic_search(entry.get_text()), "primary"))
        return line

    def start_epic_search(self, term):
        term = term.strip()[:120]
        if not term:
            return
        self.epic_search_query = term
        self.epic_search_results = []
        self.epic_search_pending = True
        self.epic_search_error = ""
        self.epic_search_revision += 1
        revision = self.epic_search_revision
        if self.active_page == "Epic Search":
            self.draw_epic_results()
        else:
            self.navigate("Epic Search")

        def finish(offers, error):
            if not self.closed and revision == self.epic_search_revision:
                self.epic_search_pending = False
                self.epic_search_results = offers
                self.epic_search_error = error
                if self.active_page == "Epic Search":
                    self.draw_epic_results()
            return GLib.SOURCE_REMOVE

        def worker():
            try:
                offers = stores.epic_catalog_search(term)
            except ValueError as error:
                GLib.idle_add(finish, [], str(error))
            else:
                GLib.idle_add(finish, offers, "")

        Thread(target=worker, daemon=True).start()

    def epic_search_page(self):
        back = button("Back to Store", lambda: self.navigate("Store"), glyph="go-previous-symbolic")
        back.set_halign(Gtk.Align.START)
        push(self.page, back)
        push(self.page, self.panel("Epic Games Store", "system-search-symbolic", self.epic_search_field()))
        self.epic_results_box = col(7)
        push(self.page, self.panel("Search results", "view-list-symbolic", self.epic_results_box))
        self.draw_epic_results()

    def draw_epic_results(self):
        box = self.epic_results_box
        clear(box)
        self.preview_meters.clear()
        words = self.epic_search_query.casefold().split()
        owned = sorted((game for game in self.games.values() if game.kind == "Epic Games"),
                       key=lambda game: game.name.casefold())
        matches = {game.key: game for game in owned if all(word in game.name.casefold() for word in words)}
        public = []
        seen = set()
        if self.epic_search_results:
            metadata = [(game, game_art.epic_metadata(game.store_id)) for game in owned]
            for offer in self.epic_search_results:
                match = next((game for game, data in metadata if offer.matches(game.name, data)), None)
                if match:
                    matches.setdefault(match.key, match)
                elif offer.url not in seen:
                    seen.add(offer.url)
                    public.append(offer)
        for game in matches.values():
            label, glyph = self.game_action(game)
            launch = button(label, lambda game=game: self.launch_game(game), "primary", glyph=glyph)
            if label == "Install" and not self.legendary:
                launch.set_sensitive(False)
                launch.set_tooltip_text("Install Legendary and connect your Epic account in Store.")
            self.add_epic_result(game.name, game.status if game.installed else "In your Epic library",
                                 launch, game)
        owned_names = {game.name.casefold() for game in matches.values()}
        for offer in public:
            if offer.title.casefold() not in owned_names:
                action = button("View on Epic", lambda url=offer.url: self.open_uri(url), glyph="web-browser-symbolic")
                self.add_epic_result(offer.title, "Epic Games Store", action)
        if self.epic_search_pending:
            push(box, text("Searching Epic Games…", "muted"))
        elif self.epic_search_error:
            url = "https://store.epicgames.com/en-US/browse?" + urlencode({"q": self.epic_search_query})
            push(box, text(self.epic_search_error, "muted", wrap=True))
            push(box, button("Search on Epic", lambda: self.open_uri(url), glyph="web-browser-symbolic"))
        elif not box.get_children():
            push(box, text("No matching Epic games.", "muted"))
        box.show_all()

    def add_epic_result(self, title, status, action, game=None):
        line = style(row(8), "empty-state")
        info = col(4)
        action.set_valign(Gtk.Align.CENTER)
        if game:
            details = button(title, lambda: self.select_game(game), glyph="go-next-symbolic")
            details.set_halign(Gtk.Align.START)
            push(info, details)
        else:
            push(info, text(title, "strong", wrap=True))
        if game and self.game_downloading(game):
            push(info, self.download_preview(game))
        else:
            push(info, text(status, "muted"))
        push(line, info, True)
        push(line, action)
        push(self.epic_results_box, line)

    def cloud_page(self):
        push(self.page, self.make_hero(
            heading="Xbox Game Pass", caption="Play supported cloud titles in your browser. Sign in to Xbox to see what’s available.",
            actions=(("Open Xbox Cloud Gaming", lambda: self.open_uri(CLOUD), "applications-games-symbolic"),),
        ))

    def friends_page(self):
        content = col(9)
        push(content, text("Use your signed-in Steam session to chat, see who’s playing, and manage invites.",
                           "muted", wrap=True))
        if self.steam or self.steam_handler:
            push(content, button("Open Steam Friends", lambda: self.steam_uri("steam://open/friends"),
                                 "primary", glyph="system-users-symbolic"))
        push(content, button("Open Steam Web Chat", lambda: self.open_uri(STEAM_CHAT), glyph="web-browser-symbolic"))
        push(self.page, self.panel("Friends & Party", "system-users-symbolic", content))

    def downloads_page(self):
        self.full_downloads = col(10)
        push(self.page, self.panel("Game Downloads", "folder-download-symbolic", self.full_downloads))
        self.draw_downloads(self.full_downloads)

    def settings_page(self):
        self.page_heading("Settings")
        preferences = col(5)
        push(preferences, text("Applies to commands run here and copied Steam launch options.",
                               "muted", "small-copy", wrap=True))
        launch = push(preferences, col(0))
        options = self.state.data["options"]
        for key, title, description, glyph, available in (
            ("performance", "Performance mode", "Hold the Performance power profile while the game runs.",
             "launch-power", "performance" in self.profiles),
            ("discrete", "Discrete GPU", "Prefer the dedicated GPU when launching a game.",
             "launch-gpu", self.discrete_available),
            ("hud", "MangoHud overlay", "Show FPS and hardware stats." if self.hud_available else "Requires MangoHud.",
             "launch-overlay", self.hud_available),
        ):
            preference = style(row(11), "preference")
            push(preference, self.icon_plate(glyph))
            detail = col(3)
            detail.set_valign(Gtk.Align.CENTER)
            push(detail, text(title, "strong"))
            push(detail, text(description, "muted", "small-copy", wrap=True))
            push(preference, detail, True)
            switch = Gtk.Switch(sensitive=available)
            switch.set_active(available and options.get(key) is True)
            switch.set_valign(Gtk.Align.CENTER)
            switch.get_accessible().set_name(title)
            switch.connect("notify::active", lambda widget, _prop, key=key: self.set_option(key, widget.get_active()))
            push(preference, switch)
            push(launch, preference)
        push(self.page, self.panel("Launch preferences", "applications-games-symbolic", preferences))

        tools = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.NONE, homogeneous=True, column_spacing=9, row_spacing=9,
                            min_children_per_line=1, max_children_per_line=2)
        tools.set_activate_on_single_click(False)
        command = Gtk.Entry(placeholder_text="Game executable and arguments")
        command.get_accessible().set_name("Game executable and arguments")
        command.set_width_chars(12)
        command.connect("activate", lambda *_: self.run_typed(command.get_text()))
        line = row(6)
        push(line, command, True)
        push(line, button("Run", lambda: self.run_typed(command.get_text()), "primary"))
        tools.add(self.panel("Run a command", "launch-terminal", line))
        steam = col(6)
        push(steam, text("Paste into Properties → Launch Options in native Steam.", "muted", "small-copy", wrap=True))
        copy = button("Copy launch options", self.copy_steam, glyph="edit-copy-symbolic")
        copy.set_halign(Gtk.Align.START)
        push(steam, copy)
        tools.add(self.panel("Steam launch options", "edit-copy-symbolic", steam))
        push(self.page, tools)

        system = col(0)
        for device in self.devices:
            device_row = style(row(10), "preference", "driver-row")
            push(device_row, self.icon_plate("launch-gpu", 17))
            push(device_row, text(device.name, "strong", wrap=True), True)
            driver = text(device.driver or "No kernel driver", "driver-chip")
            driver.set_valign(Gtk.Align.CENTER)
            push(device_row, driver)
            push(system, device_row)
        if not self.devices:
            push(system, text("No graphics devices detected.", "muted"))
        rescan = button("Rescan", self.rescan, glyph="view-refresh-symbolic")
        rescan.set_tooltip_text("Rescan library and hardware")
        push(self.page, self.panel("Graphics & drivers", "launch-gpu", system, action=rescan))

    def rescan(self):
        self.art_unavailable.clear()
        self.refresh_clients()
        self.refresh_hardware()
        self.show_notice("Refreshing game and hardware data.")

    def edit_game(self, game=None):
        existing = self.state.data["custom"].get(game.key, {}) if game else {}
        dialog = Gtk.Dialog(title="Edit Game" if game else "Add Game", transient_for=self, modal=True)
        style(dialog, "gaming-window")
        dialog.add_button("Cancel", Gtk.ResponseType.CANCEL)
        if game:
            dialog.add_button("Remove Shortcut", Gtk.ResponseType.REJECT)
        dialog.add_button("Save", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        dialog.set_default_size(460, -1)
        fields = dialog.get_content_area()
        fields.set_border_width(14)
        fields.set_spacing(8)
        name = Gtk.Entry(text=existing.get("name", ""), placeholder_text="Game name")
        command = Gtk.Entry(text=existing.get("command", ""), placeholder_text="Executable and optional arguments")
        genre = Gtk.ComboBoxText()
        genre.append("", "Uncategorized")
        for label in sorted(set(library.GENRES.values())):
            genre.append(label, label)
        genre.set_active_id(existing.get("genre", ""))
        cover = Gtk.Entry(text=existing.get("cover", ""), placeholder_text="Optional image file")
        problem = text("", "muted", wrap=True)
        for caption, entry in (("Name", name), ("Command", command), ("Genre", genre), ("Cover art", cover)):
            label = text(caption, "strong")
            label.set_mnemonic_widget(entry)
            push(fields, label)
            if entry in (command, cover):
                item = row()
                push(item, entry, True)
                push(item, button("Browse", lambda entry=entry: self.choose_file(dialog, entry, entry is command)))
                push(fields, item)
            else:
                push(fields, entry)
        push(fields, problem)
        fields.show_all()
        while True:
            response = dialog.run()
            if response == Gtk.ResponseType.REJECT and game:
                self.state.data["custom"].pop(game.key, None)
                if game.key in self.state.data["favorites"]:
                    self.state.data["favorites"].remove(game.key)
                self.save_state()
                self.refresh_library()
                break
            if response != Gtk.ResponseType.OK:
                break
            try:
                self.checked_command(command.get_text())
                if not name.get_text().strip():
                    raise ValueError("Enter a game name.")
                if cover.get_text().strip() and load_pixbuf(Path(cover.get_text().strip()).expanduser(), 128, 128) is None:
                    raise ValueError("Choose a readable image for the cover art.")
                key = game.key if game else f"custom:{uuid4()}"
                self.state.data["custom"][key] = {"name": name.get_text().strip(), "command": command.get_text().strip(),
                                                  "genre": genre.get_active_id() or "", "cover": cover.get_text().strip()}
                self.selected = key
                self.save_state()
                self.refresh_library()
                break
            except ValueError as error:
                problem.set_text(str(error))
        dialog.destroy()

    def choose_file(self, dialog, entry, command):
        picker = Gtk.FileChooserNative.new("Choose an executable" if command else "Choose cover art",
                                          dialog, Gtk.FileChooserAction.OPEN, "Select", "Cancel")
        if not command:
            images = Gtk.FileFilter()
            images.set_name("Images")
            images.add_pixbuf_formats()
            picker.add_filter(images)
        if picker.run() == Gtk.ResponseType.ACCEPT and picker.get_filename():
            selected = picker.get_filename()
            entry.set_text(shlex.quote(selected) if command else selected)
        picker.destroy()

    def launch_prefix(self):
        options = self.state.data["options"]
        fps = options.get("fps")
        return gaming.launch_prefix(performance="performance" in self.profiles and options.get("performance") is True,
                                    discrete=self.discrete_available and options.get("discrete") is True,
                                    boost=self.boost.get_active(), hud=self.hud_available and options.get("hud") is True,
                                    fps=fps if self.hud_available and type(fps) is int and fps in gaming.FPS_LIMITS else None,
                                    devices=self.devices, available_profiles=self.profiles)

    def copy_steam(self):
        try:
            argv = self.launch_prefix()
            if not argv:
                self.show_notice("Select a launch option first.")
                return
            clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
            clipboard.set_text(shlex.join(argv) + " %command%", -1)
            clipboard.store()
            self.show_notice("Copied Steam launch options.")
        except ValueError as error:
            self.show_notice(str(error), True)

    def checked_command(self, value):
        command = shlex.split(value)
        if not command:
            raise ValueError("Enter a game executable or command.")
        command[0] = os.path.expanduser(command[0])
        if not shutil.which(command[0]):
            raise ValueError(f"Executable unavailable: {command[0]}")
        return command

    def run_typed(self, value, game=None):
        try:
            command = self.checked_command(value)
            process = Gio.Subprocess.new(self.launch_prefix() + command, Gio.SubprocessFlags.NONE)
        except (GLib.Error, ValueError) as error:
            self.show_notice(str(error), True)
            return
        title = game.name if game else Path(command[0]).name
        self.launched(game.key if game else "command:" + command[0], title)
        def finished(child, result):
            if self.closed:
                return
            try:
                child.wait_finish(result)
                if not child.get_successful():
                    self.show_notice(f"{title} closed with an error.", True)
            except GLib.Error as error:
                self.show_notice(error.message, True)
        process.wait_async(None, finished)

    def app_context(self):
        return self.get_display().get_app_launch_context()

    def open_uri(self, uri):
        try:
            return Gio.AppInfo.launch_default_for_uri(uri, self.app_context())
        except GLib.Error as error:
            self.show_notice(error.message, True)
            return False

    def steam_uri(self, uri):
        try:
            if self.steam_handler:
                return self.steam_handler.launch_uris([uri], self.app_context())
            if self.steam:
                Gio.Subprocess.new([self.steam, uri], Gio.SubprocessFlags.NONE)
                return True
        except GLib.Error as error:
            self.show_notice(error.message, True)
            return False
        self.show_notice("Install Steam to open this in the client.", True)
        return False

    def game_downloading(self, game):
        return game.key in self.download_states

    def fortnite_cloud_available(self, game):
        return game.kind == "Epic Games" and game.store_id == "Fortnite"

    def open_fortnite_cloud(self):
        if self.open_uri(FORTNITE_CLOUD):
            self.show_notice("Opened Fortnite on Xbox Cloud Gaming.")

    def game_action(self, game):
        if self.game_downloading(game):
            return "View download", "folder-download-symbolic"
        if game.installed and self.fortnite_cloud_available(game):
            return "Play in browser", "web-browser-symbolic"
        if game.installed:
            return "Play", "media-playback-start-symbolic"
        return "Install", "folder-download-symbolic"

    def download_preview(self, game, compact=False):
        meter = DownloadMeter(self.download_states[game.key], compact=compact)
        self.preview_meters.setdefault(game.key, []).append(meter)
        return meter

    def refresh_download_views(self):
        states = self.current_downloads()
        if states == self.download_states and self.downloads_box.get_children():
            return
        self.download_states = states
        self.draw_downloads(self.downloads_box, limit=2)
        if self.active_page == "Downloads":
            self.draw_downloads(self.full_downloads)
        for key, meters in self.preview_meters.items():
            if key in states:
                for meter in meters:
                    meter.update(states[key])

    def poll_epic_downloads(self):
        exited = [(appid, transfer) for appid, transfer in self.epic_downloads.items()
                  if transfer.process is not None
                  and stores.epic_process_log(transfer.process, self.legendary, self.epic_log_dir) != (appid, transfer.log)]
        if not exited:
            if self.epic_downloads:
                self.refresh_download_views()
            return GLib.SOURCE_CONTINUE
        active = stores.active_epic_installs(self.legendary, self.epic_log_dir)
        changed = False
        for appid, transfer in exited:
            if appid in active:
                transfer.process = active[appid][0]
                continue
            changed = True
            completed = stores.epic_install_completed(transfer.log)
            if transfer.action == "pause" and not completed:
                transfer.process = None
                continue
            del self.epic_downloads[appid]
            self.clear_epic_intent(appid)
            if completed:
                self.show_notice(f"Installed {transfer.title}.")
            elif transfer.action == "cancel":
                self.show_notice(f"Cancelled the download for {transfer.title}.")
            else:
                self.show_notice(f"The Epic install stopped. Check the download log at {transfer.log}.", True)
        if changed:
            self.refresh_download_views()
            self.refresh_library()
            self.scan_installed_games()
        return GLib.SOURCE_CONTINUE

    def clear_epic_intent(self, appid):
        try:
            stores.save_epic_download_intent(self.epic_log_dir, appid, "", "")
        except OSError:
            LOG.warning("Could not clear the Epic download state for %s", appid, exc_info=True)

    def confirm_cancel_epic(self, appid):
        transfer = self.epic_downloads.get(appid)
        if transfer is None:
            return
        dialog = Gtk.MessageDialog(transient_for=self, modal=True, message_type=Gtk.MessageType.QUESTION,
                                   text=f"Cancel the download for {transfer.title}?")
        style(dialog, "gaming-window")
        dialog.format_secondary_text("Downloaded files stay available if you install the game again.")
        dialog.add_button("Keep download", Gtk.ResponseType.CLOSE)
        dialog.add_button("Cancel download", Gtk.ResponseType.ACCEPT)
        dialog.set_default_response(Gtk.ResponseType.CLOSE)
        response = dialog.run()
        dialog.destroy()
        if response == Gtk.ResponseType.ACCEPT and self.epic_downloads.get(appid) is transfer:
            self.stop_epic(appid, "cancel")

    def stop_epic(self, appid, action):
        transfer = self.epic_downloads.get(appid)
        if transfer is None or (transfer.process is not None and transfer.action):
            return
        try:
            if transfer.process is None:
                if action == "cancel":
                    stores.save_epic_download_intent(self.epic_log_dir, appid, "", "")
                    del self.epic_downloads[appid]
                    self.refresh_download_views()
                    self.refresh_library()
                    self.show_notice(f"Cancelled the download for {transfer.title}.")
                return
            stores.save_epic_download_intent(self.epic_log_dir, appid, transfer.title, action)
            try:
                stores.interrupt_epic_install(self.legendary, self.epic_log_dir, appid, transfer.process)
            except OSError:
                self.clear_epic_intent(appid)
                raise
        except ProcessLookupError:
            self.poll_epic_downloads()
        except OSError as error:
            self.show_notice(f"Could not {action} the Epic download. {error}", True)
        else:
            transfer.action = action
            self.refresh_download_views()

    def resume_epic(self, appid):
        transfer = self.epic_downloads.get(appid)
        if transfer and transfer.process is None:
            self.start_epic_transfer(appid, transfer.title)

    def install_epic(self, game):
        self.start_epic_transfer(game.store_id, game.name)

    def start_epic_transfer(self, appid, title):
        self.poll_epic_downloads()
        if any(transfer.process is not None for transfer in self.epic_downloads.values()):
            self.show_notice("Pause or finish the current Epic download before starting another.")
            return
        paused = self.epic_downloads.get(appid)
        try:
            argv = stores.epic_install_command(self.legendary, appid)
            self.epic_log_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
            log = self.epic_log_dir / f"{appid}.log"
            if paused:
                stores.save_epic_download_intent(self.epic_log_dir, appid, "", "")
            with os.fdopen(os.open(log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600), "ab", buffering=0) as journal:
                offset = journal.seek(0, os.SEEK_END)
                journal.write(stores.DOWNLOAD_SESSION)
                launcher = Gio.SubprocessLauncher.new(Gio.SubprocessFlags.STDERR_MERGE)
                try:
                    launcher.take_stdout_fd(os.dup(journal.fileno()))
                    process = launcher.spawnv(argv)
                except (OSError, GLib.Error):
                    journal.truncate(offset)
                    raise
                finally:
                    launcher.close()
        except (OSError, ValueError, GLib.Error) as error:
            if paused:
                try:
                    stores.save_epic_download_intent(self.epic_log_dir, appid, title, "pause")
                except OSError:
                    LOG.warning("Could not restore the paused download state for %s", appid, exc_info=True)
            self.show_notice(f"Could not start the Epic install. {error}", True)
            return
        self.epic_downloads[appid] = EpicTransfer(title, log, Path("/proc") / (process.get_identifier() or "0"))
        self.refresh_download_views()
        self.refresh_library()

    def launch_game(self, game):
        if game.key in self.uninstalling:
            self.show_notice(f"{game.name} is being uninstalled.")
            return
        if game.command:
            self.run_typed(game.command, game)
            return
        try:
            if self.game_downloading(game):
                self.navigate("Downloads")
                return
            if game.installed and self.fortnite_cloud_available(game):
                self.open_fortnite_cloud()
                return
            if game.local and game.local.uri:
                launched = self.open_uri(game.local.uri)
            elif game.kind == "Steam" and stores.STEAM_APP.fullmatch(game.store_id):
                if not game.installed:
                    if self.steam_uri(f"steam://install/{game.store_id}"):
                        self.show_notice(f"Continue the installation of {game.name} in Steam.")
                    return
                launched = self.steam_uri(f"steam://rungameid/{game.store_id}")
            elif game.kind == "Epic Games":
                if not game.installed:
                    self.install_epic(game)
                    return
                self.launch_epic(game)
                return
            else:
                launched = game.app.launch([], self.app_context())
            if launched and game.kind != "Launcher":
                self.launched(game.key, game.name)
        except GLib.Error as error:
            self.show_notice(error.message, True)

    def launch_epic(self, game):
        if game.key in self.epic_launches:
            self.show_notice(f"Legendary is still starting {game.name}.")
            return
        if not self.legendary or not stores.EPIC_APP.fullmatch(game.store_id):
            self.show_notice("Install Legendary to launch this Epic game.", True)
            return
        logs = self.epic_log_dir.with_name("gaming-launches")
        log = logs / f"{game.store_id}.log"
        try:
            logs.mkdir(mode=0o700, parents=True, exist_ok=True)
            launcher = Gio.SubprocessLauncher.new(Gio.SubprocessFlags.STDERR_MERGE)
            try:
                launcher.take_stdout_fd(os.open(log, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600))
                process = launcher.spawnv([self.legendary, "launch", game.store_id])
            finally:
                launcher.close()
        except (OSError, GLib.Error) as error:
            self.show_notice(f"Could not start Legendary. {error}", True)
            return
        self.epic_launches.add(game.key)
        self.show_notice(f"Starting {game.name} through Legendary…")

        def finished(child, result):
            self.epic_launches.discard(game.key)
            if self.closed:
                return
            try:
                child.wait_finish(result)
                ok = child.get_successful()
            except GLib.Error:
                ok = False
            if ok:
                self.launched(game.key, game.name, f"Launch sent to Legendary for {game.name}.")
            else:
                output = stores.epic_log_tail(log)
                if b"No such file or directory: 'wine'" in output:
                    self.show_notice(f"{game.name} needs Wine or a compatible runner configured in Legendary.", True)
                else:
                    self.show_notice(f"Legendary could not launch {game.name}. See {log} for details.", True)

        process.wait_async(None, finished)

    def launched(self, key, name, message=None):
        try:
            self.state.record_launch(key, name)
            if self.active_page == "Home":
                self.draw_page()
            self.show_notice(message or f"Launching {name}…")
        except OSError as error:
            self.show_notice(f"Launched {name}, but could not save recent activity. {error}", True)

    def key_press(self, _window, event):
        if event.keyval == Gdk.KEY_k and event.state & Gdk.ModifierType.CONTROL_MASK:
            self.search.grab_focus()
            return True
        if event.keyval == Gdk.KEY_Escape and self.search.get_text():
            self.search.set_text("")
            return True
        if self.active_page == "Game" and (event.keyval == Gdk.KEY_Escape or
                event.keyval == Gdk.KEY_Left and event.state & Gdk.ModifierType.MOD1_MASK):
            self.leave_game_page()
            return True
        return False

    def on_destroy(self, _window):
        self.closed = True
        if self.art_workers_started:
            for _ in range(3):
                self.art_queue.put(None)
        self.art_waiting.clear()
        for source in self.sources:
            GLib.source_remove(source)
        if self.theme_monitor:
            self.theme_monitor.cancel()
        self.app_monitor.disconnect(self.app_changed)
        Gtk.StyleContext.remove_provider_for_screen(self.get_screen(), self.provider)


def connected_controllers():
    try:
        gi.require_version("GUdev", "1.0")
        from gi.repository import GUdev
    except (ImportError, ValueError):
        return [(gaming.read(path / "device/name") or "Gamepad", None)
                for path in sorted(Path("/sys/class/input").glob("js*"))]
    controllers = {}
    for device in GUdev.Client.new(["input"]).query_by_subsystem("input"):
        if device.get_property("ID_INPUT_JOYSTICK") != "1" or not device.get_name().startswith("event"):
            continue
        parent = device.get_parent()
        if parent is None:
            continue
        name = parent.get_sysfs_attr("name") or device.get_property("ID_MODEL") or "Gamepad"
        input_path = Path(parent.get_sysfs_path())
        battery = None
        for folder in (input_path, *list(input_path.parents)[:3]):
            readings = (gaming.number(file) for file in folder.glob("power_supply/*/capacity"))
            battery = next((value for value in readings if value is not None and 0 <= value <= 100), None)
            if battery is not None:
                break
        controllers[str(input_path)] = (name, battery)
    return sorted(controllers.values(), key=lambda item: item[0])


class GamingApplication(Gtk.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID)
        self.startup_failed = False
        self.tray_indicator = None
        self.tray_status = None
        self.tray_supported = True

    def set_backgrounded(self, backgrounded):
        if backgrounded and self.tray_indicator is None and self.tray_supported:
            self.create_tray_indicator()
        if self.tray_indicator is not None:
            self.tray_indicator.set_status(self.tray_status.ACTIVE if backgrounded else self.tray_status.PASSIVE)

    def create_tray_indicator(self):
        try:
            gi.require_version("AyatanaAppIndicator3", "0.1")
            from gi.repository import AyatanaAppIndicator3 as indicator
        except (ImportError, ValueError):
            try:
                gi.require_version("AppIndicator3", "0.1")
                from gi.repository import AppIndicator3 as indicator
            except (ImportError, ValueError):
                self.tray_supported = False
                LOG.info("AppIndicator is unavailable for the Gaming Hub tray")
                return
        self.tray_indicator = indicator.Indicator.new(
            APP_ID, "dmon-gaming", indicator.IndicatorCategory.APPLICATION_STATUS)
        self.tray_status = indicator.IndicatorStatus
        self.tray_indicator.set_title("Dmon Gaming Hub")
        menu = Gtk.Menu()
        restore = Gtk.MenuItem(label="Open Dmon Gaming Hub")
        restore.connect("activate", lambda *_: self.activate())
        menu.append(restore)
        quit_item = Gtk.MenuItem(label="Quit Gaming Hub")
        quit_item.connect("activate", lambda *_: self.quit())
        menu.append(quit_item)
        menu.show_all()
        self.tray_indicator.set_menu(menu)
        self.tray_indicator.set_secondary_activate_target(restore)

    def do_activate(self):
        window = next((candidate for candidate in self.get_windows() if isinstance(candidate, GamingWindow)), None)
        if window is None:
            try:
                window = GamingWindow(self)
            except Exception:
                self.startup_failed = True
                LOG.exception("Could not create the Gaming Hub window")
                self.quit()
                return
        else:
            window.bring_to_current_workspace()
        self.set_backgrounded(False)
        window.show_all()
        modal = next((dialog for dialog in Gtk.Window.list_toplevels()
                      if dialog.get_transient_for() is window and dialog.get_modal() and dialog.get_visible()), None)
        (modal or window).present()

    def do_shutdown(self):
        self.set_backgrounded(False)
        Gtk.Application.do_shutdown(self)


def main():
    GLib.set_prgname(APP_ID)
    application = GamingApplication()
    result = application.run([])
    return 1 if application.startup_failed else result
