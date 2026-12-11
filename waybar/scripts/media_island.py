"""Shared Dynamic Island media player widget & MPRIS helpers for Dmon popups."""
import math
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango

data_home = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
for lib in (data_home / "dmon/lib", Path("/usr/share/dmon/lib")):
    if (lib / "dmon_theme.py").is_file():
        sys.path.insert(0, str(lib))
        break
try:
    from dmon_theme import rgb as _rgb
except ImportError:  # Dmon Core not installed: keep the Void defaults
    def _rgb(_name):
        return 0.72, 0.96, 0.24


FOCUS_SCRIPT = str(Path(__file__).with_name("media-focus-window.sh"))
MPRIS_PREFIX = "org.mpris.MediaPlayer2."
MPRIS_PATH = "/org/mpris/MediaPlayer2"
COVER_HOSTS = {"i.scdn.co", "i.ytimg.com", "image-cdn-ak.spotifycdn.com"}


def fmt_time(sec):
    if sec is None or sec < 0:
        return "0:00"
    s = int(sec)
    m, r = divmod(s, 60)
    h, m = divmod(m, 60)
    return f"{h}:{m:02d}:{r:02d}" if h else f"{m}:{r:02d}"


def query_player(preferred=None):
    """Read the selected MPRIS player and the available source names."""
    try:
        bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        names, = bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus",
                               "org.freedesktop.DBus", "ListNames", None, None,
                               Gio.DBusCallFlags.NONE, 600, None).unpack()
    except GLib.Error:
        return None

    players = {}
    for name in sorted(names):
        if not name.startswith(MPRIS_PREFIX):
            continue
        try:
            props, = bus.call_sync(name, MPRIS_PATH, "org.freedesktop.DBus.Properties", "GetAll",
                                   GLib.Variant("(s)", ("org.mpris.MediaPlayer2.Player",)), None,
                                   Gio.DBusCallFlags.NO_AUTO_START, 350, None).unpack()
        except GLib.Error:
            continue
        instance = name.removeprefix(MPRIS_PREFIX)
        players[instance] = props
    if not players:
        return None

    instance = preferred if preferred in players else next(
        (key for key, props in players.items() if props.get("PlaybackStatus") == "Playing"), next(iter(players))
    )
    props = players[instance]
    metadata = props.get("Metadata", {})
    artists = metadata.get("xesam:artist", [])
    player = player_name(instance)
    position = props.get("Position")
    length = metadata.get("mpris:length")
    return {
        "instance": instance,
        "players": tuple(players),
        "status": props.get("PlaybackStatus", "Stopped"),
        "title": metadata.get("xesam:title") or "Unknown track",
        "artist": ", ".join(artists) if artists else player,
        "album": metadata.get("xesam:album", ""),
        "player": player,
        "art_url": metadata.get("mpris:artUrl", ""),
        "pos": position / 1_000_000 if position is not None else None,
        "length": length / 1_000_000 if length is not None else None,
        "volume": props.get("Volume"),
        "play": props.get("CanPause" if props.get("PlaybackStatus") == "Playing" else "CanPlay", False),
        "next": props.get("CanGoNext", False),
        "previous": props.get("CanGoPrevious", False),
        "seek": props.get("CanSeek", False),
    }


def player_name(instance):
    name = instance.split(".")[0]
    return {"vlc": "VLC", "mpv": "mpv", "plasma-browser-integration": "Browser"}.get(name, name.title())


class _CoverRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, new_url):
        return None


def _read_cover(url, size):
    try:
        uri = urllib.parse.urlsplit(url)
        if uri.scheme == "file" and uri.netloc in ("", "localhost"):
            path, _ = GLib.filename_from_uri(url)
            if os.path.isfile(path):
                return GdkPixbuf.Pixbuf.new_from_file_at_scale(path, size, size, True)
        if uri.scheme == "https" and uri.hostname in COVER_HOSTS and uri.port in (443, None):
            opener = urllib.request.build_opener(_CoverRedirect)
            with opener.open(url, timeout=3) as response:
                image = response.read(2_000_001)
            if len(image) <= 2_000_000:
                stream = Gio.MemoryInputStream.new_from_bytes(GLib.Bytes.new(image))
                return GdkPixbuf.Pixbuf.new_from_stream_at_scale(stream, size, size, True, None)
    except (OSError, GLib.Error, ValueError):
        pass
    return None


def _run_playerctl(player, *args):
    try:
        cmd = ["playerctl"] + (["-p", player] if player else []) + list(args)
        subprocess.Popen(
            cmd,
            start_new_session=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        pass


def focus_player_window(player):
    try:
        subprocess.Popen(
            ["sh", FOCUS_SCRIPT, player],
            start_new_session=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        pass


class _WaveArt(Gtk.DrawingArea):
    """Rounded cover art with a theme-colored waveform when art is unavailable."""

    def __init__(self, size=44):
        super().__init__()
        self.size = size
        self.set_size_request(size, size)
        self.pixbuf = None
        self.playing = False
        self.phase = 0.0
        self._url = ""
        self.connect("draw", self._draw)
        self.connect("destroy", lambda *_: setattr(self, "_url", ""))

    def set_state(self, art_url, playing):
        self.playing = playing
        url = art_url or ""
        if url != self._url:
            self._url = url
            self.pixbuf = None
            if url:
                threading.Thread(target=self._load_cover, args=(url, self.size * self.get_scale_factor()),
                                 daemon=True).start()
        self.queue_draw()

    def _load_cover(self, url, size):
        pixbuf = _read_cover(url, size)
        GLib.idle_add(self._show_cover, url, pixbuf)

    def _show_cover(self, url, pixbuf):
        if self._url == url:
            self.pixbuf = pixbuf
            self.queue_draw()
        return False

    def step(self):
        if self.playing and self.pixbuf is None:
            self.phase += 0.35
            self.queue_draw()

    def _draw(self, _w, cr):
        w = h = self.size
        r = 10 if w == 44 else 14
        cr.new_sub_path()
        cr.arc(w - r, r, r, -math.pi / 2, 0)
        cr.arc(w - r, h - r, r, 0, math.pi / 2)
        cr.arc(r, h - r, r, math.pi / 2, math.pi)
        cr.arc(r, r, r, math.pi, 3 * math.pi / 2)
        cr.close_path()
        cr.clip()

        if self.pixbuf is not None:
            scale = max(w / self.pixbuf.get_width(), h / self.pixbuf.get_height())
            cr.scale(scale, scale)
            Gdk.cairo_set_source_pixbuf(cr, self.pixbuf, (w / scale - self.pixbuf.get_width()) / 2,
                                       (h / scale - self.pixbuf.get_height()) / 2)
            cr.paint()
            return False

        cr.set_source_rgba(*_rgb("accent"), 0.11)
        cr.paint()
        bars = 5
        bw = gap = w * 0.075
        total_w = bars * bw + (bars - 1) * gap
        x0 = (w - total_w) / 2.0
        for i in range(bars):
            amp = (0.35 + 0.55 * abs(math.sin(self.phase + i * 0.85))) if self.playing else 0.22
            bh = max(w * 0.13, w * 0.55 * amp)
            bx = x0 + i * (bw + gap)
            by = (h - bh) / 2.0
            cr.set_source_rgba(*_rgb("accent"), 0.95 if self.playing else 0.45)
            cr.rectangle(bx, by, bw, bh)
            cr.fill()
        return False


class DynamicIslandPlayer(Gtk.Box):
    """Dynamic Island-style media player card for notifications & media popups."""

    def __init__(self, compact=True, on_focus=None, on_visibility=None):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=6 if compact else 12)
        self.on_focus = on_focus
        self._state = None
        self._seeking = False
        self._observed = 0.0
        self._preferred = None
        self._sources = ()
        self._compact = compact
        self.get_style_context().add_class("media-island")
        if not compact:
            self.get_style_context().add_class("media-expanded")

        top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10 if compact else 14)
        self._art = _WaveArt(44 if compact else 88)
        self._art.set_valign(Gtk.Align.CENTER)
        top.pack_start(self._art, False, False, 0)

        info = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2 if compact else 4)
        info.set_valign(Gtk.Align.CENTER)

        kicker = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=5)
        self._dot = Gtk.Label(label="●")
        self._dot.get_style_context().add_class("media-dot")
        self._player_lbl = Gtk.Label(xalign=0)
        self._player_lbl.set_xalign(0.0)
        self._player_lbl.get_style_context().add_class("media-kicker")
        kicker.pack_start(self._dot, False, False, 0)
        kicker.pack_start(self._player_lbl, True, True, 0)

        self._title_lbl = Gtk.Label(label="Nothing playing")
        self._title_lbl.set_xalign(0.0)
        self._title_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        self._title_lbl.set_max_width_chars(20 if compact else 26)
        self._title_lbl.get_style_context().add_class("media-title")

        self._artist_lbl = Gtk.Label(label="Play audio or video in any app.")
        self._artist_lbl.set_xalign(0.0)
        self._artist_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        self._artist_lbl.set_max_width_chars(22 if compact else 28)
        self._artist_lbl.get_style_context().add_class("media-artist")

        self._kicker = kicker
        self._kicker.show_all()
        self._kicker.set_no_show_all(True)
        info.pack_start(self._kicker, False, False, 0)
        info.pack_start(self._title_lbl, False, False, 0)
        info.pack_start(self._artist_lbl, False, False, 0)
        top.pack_start(info, True, True, 0)

        ctrls = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4 if compact else 10)
        ctrls.set_valign(Gtk.Align.CENTER)
        self._prev_btn = self._btn("󰒮", "Previous song", lambda: self._nav("previous"), "media-ctrl-btn")
        self._play_btn = self._btn("󰐊", "Play / Pause", lambda: self._act("play-pause"), "media-ctrl-btn", "media-play-btn")
        self._next_btn = self._btn("󰒭", "Next song", lambda: self._nav("next"), "media-ctrl-btn")
        self._focus_btn = self._btn("󰖯", "Focus player window", self._focus, "media-ctrl-btn")
        for b in (self._prev_btn, self._play_btn, self._next_btn):
            ctrls.pack_start(b, False, False, 0)
        if compact:
            ctrls.pack_start(self._focus_btn, False, False, 0)
            top.pack_end(ctrls, False, False, 0)
        self.pack_start(top, False, False, 0)

        self._prog_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL if compact else Gtk.Orientation.VERTICAL,
                                 spacing=6 if compact else 0)
        self._pos_lbl = Gtk.Label(label="0:00")
        self._pos_lbl.get_style_context().add_class("media-time")

        self._scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, 0.0, 100.0, 1.0)
        self._scale.set_draw_value(False)
        self._scale.set_hexpand(True)
        self._scale.get_accessible().set_name("Playback position")
        self._scale.set_valign(Gtk.Align.CENTER)
        self._scale.get_style_context().add_class("media-scale")
        self._scale.connect("button-press-event", self._on_scale_press)
        self._scale.connect("button-release-event", self._on_scale_release)
        self._scale.connect("change-value", self._on_scale_change)

        self._len_lbl = Gtk.Label(label="0:00")
        self._len_lbl.get_style_context().add_class("media-time")
        if compact:
            self._prog_box.pack_start(self._pos_lbl, False, False, 0)
            self._prog_box.pack_start(self._scale, True, True, 0)
            self._prog_box.pack_start(self._len_lbl, False, False, 0)
        else:
            times = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL)
            times.pack_start(self._pos_lbl, False, False, 0)
            times.pack_end(self._len_lbl, False, False, 0)
            self._prog_box.pack_start(self._scale, False, False, 0)
            self._prog_box.pack_start(times, False, False, 0)
        self._prog_box.set_no_show_all(True)
        for child in self._prog_box.get_children():
            child.show_all()
        self.pack_start(self._prog_box, False, False, 0)

        self._source = None
        self._volume = None
        self._volume_handler = 0
        self._volume_pending = 0
        if not compact:
            footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            footer.get_style_context().add_class("media-footer")
            footer.set_center_widget(ctrls)
            extras = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
            self._volume = Gtk.VolumeButton()
            self._volume.set_tooltip_text("Player volume")
            self._volume.get_accessible().set_name("Player volume")
            self._volume.get_style_context().add_class("media-ctrl-btn")
            self._volume.set_no_show_all(True)
            self._volume_handler = self._volume.connect("value-changed", self._change_volume)
            extras.pack_start(self._volume, False, False, 0)
            extras.pack_start(self._focus_btn, False, False, 0)
            footer.pack_end(extras, False, False, 0)
            self._source = Gtk.MenuButton()
            self._source.set_image(Gtk.Image.new_from_icon_name("media-playlist-consecutive-symbolic",
                                                                Gtk.IconSize.BUTTON))
            self._source.get_image().show()
            self._source.set_tooltip_text("Choose playback source")
            self._source.get_accessible().set_name("Choose playback source")
            self._source.get_style_context().add_class("media-ctrl-btn")
            self._source.set_no_show_all(True)
            footer.pack_start(self._source, False, False, 0)
            self.pack_start(footer, False, False, 0)

        self._on_visibility = on_visibility
        self._querying = False
        self._gone = False
        self.connect("destroy", lambda *_: setattr(self, "_gone", True))
        # compact (notification centre): collapse entirely while idle, so the
        # parent's show_all() must not force it visible
        if compact:
            self.set_no_show_all(True)
            for c in self.get_children():
                c.show_all()
        self._show(None)
        self.refresh()

    @staticmethod
    def _btn(glyph, tip, cb, *classes):
        b = Gtk.Button(label=glyph)
        b.set_tooltip_text(tip)
        b.get_accessible().set_name(tip)
        for c in classes:
            b.get_style_context().add_class(c)
        b.connect("clicked", lambda *_: cb())
        return b

    def _inst(self):
        return self._state["instance"] if self._state else None

    def _act(self, cmd):
        if self._state and (cmd != "play-pause" or self._state["play"]):
            _run_playerctl(self._inst(), cmd)
            GLib.timeout_add(160, lambda: (self.refresh(), False)[1])

    def _hertix_pid(self):
        if self._inst().split(".")[0] != "mpv":
            return None
        # If Hertix TUI is running (single-file mpv), signal it directly for queue next/prev
        pid_file = os.path.join(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"), "hertix-tui.pid")
        try:
            with open(pid_file) as f:
                pid = int(f.read().strip())
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                if b"hertix" not in f.read().lower():
                    raise ValueError("stale pid file")
            return pid
        except (OSError, ValueError):
            return None

    def _nav(self, direction):
        if not self._state:
            return
        pid = self._hertix_pid()
        if pid is not None:
            try:
                os.kill(pid, signal.SIGUSR1 if direction == "next" else signal.SIGUSR2)
                GLib.timeout_add(250, lambda: (self.refresh(), False)[1])
                return
            except OSError:
                pass
        self._act(direction)

    def _on_scale_press(self, _w, _ev):
        self._seeking = True
        return False

    def _on_scale_release(self, _w, _ev):
        self._seeking = False
        self._commit_seek(self._scale.get_value())
        return False

    def _on_scale_change(self, _w, _scroll, value):
        if not self._state or not self._state.get("length"):
            return False
        length = self._state["length"]
        clamped = max(0.0, min(length, float(value)))
        self._pos_lbl.set_text(fmt_time(clamped))
        if not self._seeking:
            self._commit_seek(clamped)
        return False

    def _commit_seek(self, seconds):
        if not self._state or not self._state["seek"] or not self._state["length"]:
            return
        target = max(0.0, min(self._state["length"], float(seconds)))
        self._state["pos"] = target
        self._observed = time.monotonic()
        _run_playerctl(self._inst(), "position", f"{target:.2f}")

    def seek_delta(self, delta_s):
        if self._prog_box.get_visible():
            self._commit_seek(self._scale.get_value() + delta_s)

    def _focus(self):
        if self._state:
            focus_player_window(self._inst())
            if self.on_focus:
                self.on_focus()

    def _change_volume(self, _button, volume):
        if self._volume_pending:
            GLib.source_remove(self._volume_pending)
        instance = self._inst()

        def apply_volume():
            self._volume_pending = 0
            if not self._gone and instance == self._inst():
                _run_playerctl(instance, "volume", f"{volume:.2f}")
            return False

        self._volume_pending = GLib.timeout_add(100, apply_volume)

    def tick(self):
        self._art.step()
        if self._state and self._state["status"] == "Playing" and not self._seeking and self._prog_box.get_visible():
            position = min(self._state["length"], self._state["pos"] + time.monotonic() - self._observed)
            self._scale.set_value(position)
            self._pos_lbl.set_text(fmt_time(position))
        return True

    def refresh(self):
        """Query off the UI thread: a hung player must not freeze the popup."""
        if self._querying or self._gone:
            return True
        self._querying = True
        preferred = self._preferred

        def work():
            st = None
            try:
                st = query_player(preferred)
            finally:
                GLib.idle_add(done, st)

        def done(st):
            self._querying = False
            if not self._gone:
                if preferred == self._preferred:
                    self._show(st)
                else:
                    self.refresh()
            return False

        threading.Thread(target=work, daemon=True).start()
        return True

    def _select_source(self, button, instance):
        button.get_ancestor(Gtk.Popover).popdown()
        self._preferred = instance
        self.refresh()

    def _update_sources(self, sources):
        if self._source is None or sources == self._sources:
            return
        self._sources = sources
        self._source.set_visible(len(sources) > 1)
        if len(sources) < 2:
            return
        popover = Gtk.Popover.new(self._source)
        popover.get_style_context().add_class("media-sources")
        items = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, margin=6)
        for instance in sources:
            name = player_name(instance)
            if sum(player_name(other) == name for other in sources) > 1:
                name = instance
            item = Gtk.Button(label=name, relief=Gtk.ReliefStyle.NONE, halign=Gtk.Align.FILL)
            item.connect("clicked", self._select_source, instance)
            items.pack_start(item, False, False, 0)
        popover.add(items)
        items.show_all()
        self._source.set_popover(popover)

    def _show(self, st):
        if not st or (self._state and st["instance"] != self._state["instance"]):
            self._seeking = False
        self._state = st
        self._observed = time.monotonic()
        self._update_sources(st["players"] if st else ())
        self._kicker.set_visible(bool(st))
        if self._volume is not None:
            volume = st["volume"] if st else None
            self._volume.set_visible(volume is not None)
            if volume is not None and not self._volume_pending:
                with self._volume.handler_block(self._volume_handler):
                    self._volume.set_value(volume)
        dctx = self._dot.get_style_context()
        if self._compact:
            self.set_visible(bool(st))
            if self._on_visibility:
                self._on_visibility(bool(st))
        if not st:
            dctx.remove_class("is-playing")
            dctx.remove_class("is-paused")
            self._title_lbl.set_text("Nothing playing")
            self._artist_lbl.set_text("Play audio or video in any app.")
            self._title_lbl.set_tooltip_text(None)
            self._artist_lbl.set_tooltip_text(None)
            self._play_btn.set_label("󰐊")
            self._art.set_state(None, False)
            self._prog_box.set_visible(False)
            for b in (self._prev_btn, self._play_btn, self._next_btn, self._focus_btn):
                b.set_sensitive(False)
            return False

        playing = st["status"] == "Playing"
        if playing:
            dctx.add_class("is-playing")
            dctx.remove_class("is-paused")
        else:
            dctx.remove_class("is-playing")
            dctx.add_class("is-paused")
        self._player_lbl.set_text(f"{st['player']}  ·  {st['status']}")
        self._title_lbl.set_text(st["title"])
        self._title_lbl.set_tooltip_text(st["title"])
        byline = " · ".join(filter(None, (st["artist"], st["album"] if not self._compact else "")))
        self._artist_lbl.set_text(byline)
        self._artist_lbl.set_tooltip_text(byline)
        self._play_btn.set_label("󰏤" if playing else "󰐊")
        play_name = "Pause" if playing else "Play"
        self._play_btn.set_tooltip_text(play_name)
        self._play_btn.get_accessible().set_name(play_name)

        if st["art_url"] != self._art._url or playing != self._art.playing:
            self._art.set_state(st["art_url"], playing)

        hertix = self._hertix_pid() is not None
        self._prev_btn.set_sensitive(st["previous"] or hertix)
        self._play_btn.set_sensitive(st["play"])
        self._next_btn.set_sensitive(st["next"] or hertix)
        self._focus_btn.set_sensitive(True)

        if st["length"] and st["length"] > 0 and st["pos"] is not None:
            self._prog_box.set_visible(True)
            self._scale.set_sensitive(st["seek"])
            if not self._seeking:
                self._scale.set_range(0.0, st["length"])
                self._scale.set_value(st["pos"])
                self._pos_lbl.set_text(fmt_time(st["pos"]))
            self._len_lbl.set_text(fmt_time(st["length"]))
        else:
            self._prog_box.set_visible(False)
        return True
