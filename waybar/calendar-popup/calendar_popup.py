#!/usr/bin/env python3
"""Dmon calendar popup - opened by the Waybar clock (replaces the old
`kitty -e cal -3` window). Same architecture as the Wi-Fi/Bluetooth/Volume
popups: full-screen layer-shell click catcher, PID-file toggle (a second
click closes it), only one waybar popup open at a time.

Keys: Left/Right or scroll = month, Up/Down = year, t / Home = today, Esc = close.
"""
import calendar
import datetime as dt
import fcntl
import os
import re
import shutil
import signal
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import warm  # noqa: E402  (warm-start, see warm.py)

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gtk, Gdk, Gio, GLib, GtkLayerShell, Pango

import animations

# dmon_account ships with Dmon: next to the repo checkout, or in its data folder.
_HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[1:1] = [os.path.join(_HERE, "..", "..", "core", "lib"),
                 os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"),
                              "dmon", "lib")]
try:
    import dmon_account
    import dmon_google
except ImportError:
    dmon_account = None

RUN = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
LOCK_PATH = f"{RUN}/calendar-popup.lock"
PID_PATH = f"{RUN}/calendar-popup.pid"
CSS_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)), "styles.css")

BAR_HEIGHT = 34 + 8 + 6   # waybar height + margin-top + gap (same as other popups)
GAP = 10                  # fallback edge inset when the bar anchor is unavailable
FIRST_WEEKDAY = calendar.MONDAY


def _label(text, *classes, xalign=0.5):
    lbl = Gtk.Label(label=text)
    lbl.set_xalign(xalign)
    for c in classes:
        lbl.get_style_context().add_class(c)
    return lbl


class CalendarPopup(Gtk.Window):
    def __init__(self, on_closed):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.on_closed = on_closed
        today = dt.date.today()
        self.year, self.month = today.year, today.month
        self.cal = calendar.Calendar(FIRST_WEEKDAY)

        self.get_style_context().add_class("wifi-popup")
        self.set_decorated(False)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.set_app_paintable(True)

        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "wifi-popup")  # shares swayfx blur rule
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        for edge in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.RIGHT,
                     GtkLayerShell.Edge.BOTTOM, GtkLayerShell.Edge.LEFT):
            GtkLayerShell.set_anchor(self, edge, True)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.ON_DEMAND)

        self.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.SCROLL_MASK)
        self.connect("button-press-event", self._on_outside_click)
        self.connect("key-press-event", self._on_key)
        self.connect("scroll-event", self._on_scroll)
        self.connect("realize", self._load_css)

        self._root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self._root.get_style_context().add_class("wifi-popup-panel")
        self._root.get_style_context().add_class("cal-panel")
        self._root.set_halign(Gtk.Align.CENTER)
        self._root.set_valign(Gtk.Align.START)
        self._root.set_margin_end(0)
        self.add(self._root)

        # header: ‹  November 2026  ›
        head = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL)
        head.get_style_context().add_class("wifi-header")
        self._prev = self._nav_button("\U000F0141", -1)   # 󰅁
        self._next = self._nav_button("\U000F0142", +1)   # 󰅂
        self._title = _label("", "title", "cal-title")
        self._title.set_hexpand(True)
        head.pack_start(self._prev, False, False, 0)
        head.pack_start(self._title, True, True, 0)
        head.pack_end(self._next, False, False, 0)
        self._root.pack_start(head, False, False, 0)

        self._grid = Gtk.Grid(column_homogeneous=True, row_spacing=2, column_spacing=2)
        self._grid.get_style_context().add_class("cal-grid")
        self._root.pack_start(self._grid, False, False, 0)

        self._agenda = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        self._agenda.get_style_context().add_class("cal-agenda")
        self._root.pack_start(self._agenda, False, False, 0)

        sep = Gtk.Box()
        sep.get_style_context().add_class("wifi-separator")
        self._root.pack_start(sep, False, False, 0)

        self._footer = _label("", "secondary", "cal-footer", xalign=0.0)
        self._root.pack_start(self._footer, False, False, 0)

        self._account = {}
        self._load_account()
        self._render()
        self._tick()
        GLib.timeout_add_seconds(1, self._tick)

    # ---- chrome -------------------------------------------------------
    def _load_css(self, *_):
        provider = Gtk.CssProvider()
        try:
            provider.load_from_path(CSS_PATH)
        except GLib.Error as e:
            print(f"styles.css failed to load: {e}", file=sys.stderr)
        Gtk.StyleContext.add_provider_for_screen(
            Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)

    def _nav_button(self, glyph, delta):
        b = Gtk.Button(label=glyph)
        b.get_style_context().add_class("wifi-flat")
        b.get_style_context().add_class("cal-nav")
        b.connect("clicked", lambda *_: self._shift(delta))
        return b

    def show_animated(self):
        # The popup may have been built ahead of time: read the cache again.
        self._load_account()
        self._render()
        animations.show_centered(self, self._root, BAR_HEIGHT, below_bar=True)
        self._sync_account()

    # ---- Google calendar ----------------------------------------------
    def _load_account(self):
        self._account = dmon_account.cached() if dmon_account else {}
        for child in self._agenda.get_children():
            child.destroy()
        self._agenda.set_visible(bool(self._account))
        self._agenda.set_no_show_all(not self._account)
        if not self._account:
            return
        events = dmon_account.upcoming(self._account, 4)
        status = _label(dmon_google.status(self._account), "secondary", xalign=0.0)
        status.set_ellipsize(Pango.EllipsizeMode.END)
        status.set_max_width_chars(1)
        status.set_hexpand(True)
        self._agenda.pack_start(status, False, False, 0)
        if not events:
            self._agenda.pack_start(_label("No upcoming events", "secondary", xalign=0.0), False, False, 0)
        for event in events:
            row = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
            when = dmon_account.describe(event) + ("  ·  Join video call" if event.get("meet") else "")
            for text, style in ((event["title"], "cal-event-title"), (when, "cal-event-time")):
                line = _label(text, style, xalign=0.0)
                if style == "cal-event-title" and re.fullmatch(r"#[0-9a-fA-F]{6}", event.get("color", "")):
                    line.set_markup(f'<span foreground="{event["color"]}">●</span>  '
                                    f'{GLib.markup_escape_text(text)}')
                line.set_ellipsize(Pango.EllipsizeMode.END)
                line.set_max_width_chars(1)
                line.set_hexpand(True)
                row.pack_start(line, False, False, 0)
            button = Gtk.Button()
            button.add(row)
            button.get_style_context().add_class("wifi-flat")
            button.connect("clicked", lambda _, link=event.get("meet") or event.get("link", ""): self._open(link))
            self._agenda.pack_start(button, False, False, 0)
        self._agenda.show_all()

    def _sync_account(self):
        if not (self._account and dmon_account.is_stale(self._account)):
            return
        command = shutil.which("dmon") or os.path.expanduser("~/.local/bin/dmon")
        try:
            process = Gio.Subprocess.new([command, "account", "sync", "--quiet"],
                                         Gio.SubprocessFlags.STDERR_SILENCE)
        except GLib.Error:
            return

        def done(proc, result):
            try:
                proc.wait_finish(result)
            except GLib.Error:
                return
            self._load_account()
            self._render()

        process.wait_async(None, done)

    def _open(self, link):
        if link.startswith("https://"):
            try:
                Gio.AppInfo.launch_default_for_uri(link, None)
            except GLib.Error as exc:
                print(exc, file=sys.stderr)
                return
            self.close_popup()

    # ---- content ------------------------------------------------------
    def _render(self):
        for child in self._grid.get_children():
            self._grid.remove(child)
        today = dt.date.today()
        self._title.set_text(dt.date(self.year, self.month, 1).strftime("%B %Y"))

        self._grid.attach(_label("wk", "cal-week", "cal-head"), 0, 0, 1, 1)
        for i, wd in enumerate(self.cal.iterweekdays()):
            cls = ["cal-head"] + (["cal-weekend"] if wd >= 5 else [])
            self._grid.attach(_label(calendar.day_abbr[wd][:2], *cls), i + 1, 0, 1, 1)

        busy = dmon_account.days_with_events(self._account) if self._account else {}
        weeks = self.cal.monthdatescalendar(self.year, self.month)
        while len(weeks) < 6:  # constant height while paging months
            last = weeks[-1][-1]
            weeks.append([last + dt.timedelta(days=d) for d in range(1, 8)])
        for r, week in enumerate(weeks, start=1):
            self._grid.attach(_label(f"{week[0].isocalendar()[1]:02d}", "cal-week"), 0, r, 1, 1)
            for c, day in enumerate(week):
                cls = ["cal-day"]
                if day.month != self.month:
                    cls.append("cal-other")
                elif day.weekday() >= 5:
                    cls.append("cal-weekend")
                if day == today:
                    cls.append("cal-today")
                cell = _label(str(day.day), *cls)
                if day in busy:
                    cell.get_style_context().add_class("cal-busy")
                    cell.set_tooltip_text("\n".join(busy[day][:6]))
                self._grid.attach(cell, c + 1, r, 1, 1)
        self._grid.show_all()

    def _tick(self):
        now = dt.datetime.now().astimezone()
        utc = dt.datetime.now(dt.timezone.utc)
        self._footer.set_text(
            f"{now:%a %d %b  %H:%M:%S}  ·  {now.tzname()}\n"
            f"UTC {utc:%H:%M}  ·  week {now.isocalendar()[1]:02d}  ·  day {now.timetuple().tm_yday:03d}  ·  "
            f"epoch {int(now.timestamp())}")
        return True

    def _shift(self, months):
        m = self.year * 12 + (self.month - 1) + months
        self.year, self.month = divmod(m, 12)
        self.month += 1
        self._render()

    def _today(self):
        t = dt.date.today()
        self.year, self.month = t.year, t.month
        self._render()

    # ---- events -------------------------------------------------------
    def _on_outside_click(self, _w, event):
        target = Gtk.get_event_widget(event)
        if target is None:
            return False
        x, y = target.translate_coordinates(self, event.x, event.y)
        if x is None:
            return False
        a = self._root.get_allocation()
        if not (a.x <= x < a.x + a.width and a.y <= y < a.y + a.height):
            self.close_popup()
        return False

    def _on_scroll(self, _w, event):
        d = event.direction
        if d == Gdk.ScrollDirection.SMOOTH:
            _, dx, dy = event.get_scroll_deltas()
            d = Gdk.ScrollDirection.DOWN if dy > 0 else Gdk.ScrollDirection.UP
        self._shift(1 if d == Gdk.ScrollDirection.DOWN else -1)
        return True

    def _on_key(self, _w, event):
        k = event.keyval
        if k == Gdk.KEY_Escape:
            self.close_popup()
        elif k in (Gdk.KEY_Left, Gdk.KEY_h):
            self._shift(-1)
        elif k in (Gdk.KEY_Right, Gdk.KEY_l):
            self._shift(1)
        elif k in (Gdk.KEY_Up, Gdk.KEY_k):
            self._shift(-12)
        elif k in (Gdk.KEY_Down, Gdk.KEY_j):
            self._shift(12)
        elif k in (Gdk.KEY_t, Gdk.KEY_Home):
            self._today()
        return False

    def close_popup(self):
        self.destroy()
        self.on_closed()


def main():
    existing = warm.active_pid(PID_PATH)
    if existing:
        os.kill(existing, signal.SIGUSR1)
        return

    lock_fd = os.open(LOCK_PATH, os.O_CREAT | os.O_RDWR)
    try:
        fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return

    def quit_app():
        # hard exit, same reason as the other popups (Gtk.main can hang on teardown)
        try:
            os.remove(PID_PATH)
        except FileNotFoundError:
            pass
        warm.finish()

    popup = CalendarPopup(quit_app)
    GLib.unix_signal_add(GLib.PRIORITY_HIGH, signal.SIGUSR1,
                         lambda: (popup.close_popup(), GLib.SOURCE_REMOVE)[1])
    warm.present(popup, PID_PATH)
    Gtk.main()


if __name__ == "__main__":
    warm.serve_or_run(main)
