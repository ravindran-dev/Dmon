#!/usr/bin/env python3
"""AI Usage popup - opened from the waybar module (GTK3 + gtk-layer-shell,
Wayland native: sway, Hyprland, any wlroots compositor).

Segmented HUD for Claude Code, Codex, and Antigravity with animated dual
activity rings, slim progress bars, live countdowns, and in-popup tab switching.

Keys: Esc close · R refresh · P pin · S settings · 1-4 switch tab.
"""
import fcntl
import json
import math
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
sys.path.insert(0, ROOT)
import warm  # noqa: E402

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, Gio, GLib, Gtk, GtkLayerShell, Pango  # noqa: E402

import animations  # noqa: E402
from common import DAEMON_PID, STATE_FILE  # noqa: E402
from config import config  # noqa: E402

RUN = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
PID_PATH = f"{RUN}/ai-usage-popup.pid"
PROVIDER_PATH = f"{RUN}/ai-usage-popup.provider"
LOCK_PATH = f"{RUN}/ai-usage-popup.lock"
CSS_PATH = os.path.join(HERE, "styles.css")

BAR_HEIGHT = 34 + 8 + 6
GAP = 560
WIDTH = 424
RING = 92
ACCENT = {
    "claude": ((0.851, 0.541, 0.373), (0.949, 0.733, 0.612)),
    "codex": ((0.420, 0.608, 0.910), (0.651, 0.765, 0.957)),
    "antigravity": ((0.659, 0.333, 0.969), (0.220, 0.741, 0.973)),
}
TITLE = {"claude": "Claude Code", "codex": "Codex", "antigravity": "Antigravity"}
SHORT_TITLE = {"claude": "Claude", "codex": "Codex", "antigravity": "Antigravity"}
PROVIDERS = ("claude", "codex", "antigravity")


# ---- formatting ---------------------------------------------------------------
def fmt_tokens(n):
    if n is None:
        return "—"
    for unit, div in (("B", 1e9), ("M", 1e6), ("k", 1e3)):
        if n >= div:
            return f"{n / div:.1f}{unit}".replace(".0", "")
    return str(int(n))


def fmt_left(ts):
    if not ts:
        return "reset time unknown"
    d = ts - time.time()
    if d <= 0:
        return "resetting…"
    days, rem = divmod(int(d), 86400)
    h, m = rem // 3600, rem % 3600 // 60
    if days:
        return f"resets in {days}d {h}h"
    if h:
        return f"resets in {h}h {m:02d}m"
    return f"resets in {m}m {int(d) % 60:02d}s"


def fmt_when(ts):
    if not ts:
        return "unknown"
    lt = time.localtime(ts)
    if lt[:3] == time.localtime()[:3]:
        return time.strftime("%H:%M", lt)
    return time.strftime("%b %d, %H:%M", lt)


def fmt_ago(ts):
    d = time.time() - ts
    if d < 10:
        return "just now"
    if d < 90:
        return f"{int(d)}s ago"
    if d < 5400:
        return f"{int(d // 60)} min ago"
    return f"{int(d // 3600)} h ago"


def _label(text, *classes, xalign=0.0, wrap=False, ellipsize=False, max_chars=36):
    lbl = Gtk.Label(label=text)
    lbl.set_xalign(xalign)
    if wrap:
        lbl.set_line_wrap(True)
        lbl.set_max_width_chars(max_chars)
    if ellipsize:
        lbl.set_ellipsize(Pango.EllipsizeMode.END)
        lbl.set_max_width_chars(max_chars)
    for c in classes:
        lbl.get_style_context().add_class(c)
    return lbl


def _icon_button(glyph, tip, cb, *classes):
    b = Gtk.Button(label=glyph)
    b.set_tooltip_text(tip)
    for c in ("au-icon-btn",) + classes:
        b.get_style_context().add_class(c)
    b.connect("clicked", lambda *_: cb())
    return b


# ---- rings & progress bars ----------------------------------------------------
class Rings(Gtk.DrawingArea):
    """Dual concentric activity rings, animated (ease-out) to target values."""

    def __init__(self, provider, light):
        super().__init__()
        self.provider, self.light = provider, light
        self.set_size_request(RING, RING)
        self.values = [0.0, 0.0]
        self.targets = [None, None]
        self.expired = [False, False]
        self._anim = None
        self.connect("draw", self._draw)

    def set_targets(self, targets, expired):
        self.targets, self.expired = targets, expired
        start, t0 = list(self.values), time.monotonic()
        if self._anim:
            GLib.source_remove(self._anim)

        def step():
            t = min(1.0, (time.monotonic() - t0) / 0.55)
            e = 1 - (1 - t) ** 3
            for i in range(2):
                goal = self.targets[i] if self.targets[i] is not None else 0.0
                self.values[i] = start[i] + (goal - start[i]) * e
            self.queue_draw()
            if t >= 1:
                self._anim = None
                return False
            return True

        self._anim = GLib.timeout_add(16, step)

    def _draw(self, _w, cr):
        cx = cy = RING / 2
        width = 8.5
        for i, radius in enumerate((RING / 2 - width / 2 - 2, RING / 2 - width * 1.5 - 6)):
            if self.targets[i] is None and not self.expired[i]:
                continue
            r, g, b = ACCENT[self.provider][i]
            cr.set_line_width(width)
            cr.set_line_cap(1)
            cr.set_source_rgba(r, g, b, 0.16 if not self.light else 0.20)
            if self.expired[i]:
                cr.set_dash([2, 5])
            cr.arc(cx, cy, radius, 0, 2 * math.pi)
            cr.stroke()
            cr.set_dash([])
            frac = max(0.0, min(1.0, self.values[i] / 100.0))
            if frac > 0.001 and not self.expired[i]:
                cr.set_source_rgba(r, g, b, 1.0)
                cr.arc(cx, cy, radius, -math.pi / 2, -math.pi / 2 + 2 * math.pi * frac)
                cr.stroke()
        return False


class WindowBar(Gtk.DrawingArea):
    """Slim rounded progress bar for a single quota window."""

    def __init__(self, provider, idx, frac, expired, light):
        super().__init__()
        self.rgb = ACCENT[provider][min(idx, 1)]
        self.frac = max(0.0, min(1.0, frac)) if frac is not None and not expired else 0.0
        self.light = light
        self.set_size_request(-1, 5)
        self.connect("draw", self._draw)

    def _draw(self, w, cr):
        alloc = w.get_allocation()
        width, height = alloc.width, alloc.height
        if width <= 0 or height <= 0:
            return False
        rad = height / 2.0
        r, g, b = self.rgb

        def rounded_rect(rw):
            if rw <= 0:
                return
            rw = max(rw, height) if rw > 0 else 0
            rw = min(rw, width)
            cr.new_sub_path()
            cr.arc(rw - rad, rad, rad, -math.pi / 2, math.pi / 2)
            cr.arc(rad, rad, rad, math.pi / 2, 3 * math.pi / 2)
            cr.close_path()

        cr.set_source_rgba(r, g, b, 0.16 if not self.light else 0.20)
        rounded_rect(width)
        cr.fill()
        if self.frac > 0.005:
            cr.set_source_rgba(r, g, b, 0.95)
            rounded_rect(width * self.frac)
            cr.fill()
        return False


# ---- card ---------------------------------------------------------------------
class Card(Gtk.Box):
    def __init__(self, key, light, open_dir):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        self.key = key
        self.light = light
        self.get_style_context().add_class("au-card")
        self.get_style_context().add_class(f"au-{key}")

        head = Gtk.Box(spacing=7)
        self.dot = _label("●", "au-dot")
        head.pack_start(self.dot, False, False, 0)
        head.pack_start(_label(TITLE[key], "au-card-title"), False, False, 0)
        self.plan = _label("", "au-badge")
        self.plan.set_no_show_all(True)
        head.pack_start(self.plan, False, False, 0)
        head.pack_start(Gtk.Box(), True, True, 0)
        self.asof = _label("", "au-asof")
        head.pack_start(self.asof, False, False, 0)
        self.pack_start(head, False, False, 0)

        hero = Gtk.Box(spacing=16)
        self.rings = Rings(key, light)
        self.rings.set_valign(Gtk.Align.CENTER)
        hero.pack_start(self.rings, False, False, 0)

        right = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        right.set_valign(Gtk.Align.CENTER)

        pct_row = Gtk.Box(spacing=8)
        self.big = _label("—", "au-big")
        self.big_sub = _label("", "au-meta")
        self.big_sub.set_valign(Gtk.Align.END)
        self.big_sub.set_margin_bottom(5)
        pct_row.pack_start(self.big, False, False, 0)
        pct_row.pack_start(self.big_sub, False, False, 0)
        right.pack_start(pct_row, False, False, 0)

        self.legend = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        right.pack_start(self.legend, False, False, 0)
        hero.pack_start(right, True, True, 0)
        self.pack_start(hero, False, False, 0)

        sep = Gtk.Separator(orientation=Gtk.Orientation.HORIZONTAL)
        sep.get_style_context().add_class("au-sep")
        self.pack_start(sep, False, False, 0)

        self.facts = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=5)
        self.facts.get_style_context().add_class("au-facts")
        self.pack_start(self.facts, False, False, 0)

        foot = Gtk.Box(spacing=8)
        self.err = _label("", "au-error", wrap=True, max_chars=30)
        self.err.set_no_show_all(True)
        foot.pack_start(self.err, True, True, 0)
        b = Gtk.Button(label="󰉋  Data folder")
        b.get_style_context().add_class("au-link")
        b.connect("clicked", lambda *_: open_dir(self.data_dir))
        foot.pack_end(b, False, False, 0)
        self.pack_start(foot, False, False, 0)

        self.data_dir = None
        self.windows = []
        self._countdowns = []

    def update(self, p, stale_s):
        self.data_dir = p.get("data_dir")
        self.windows = p.get("windows") or []
        plan = p.get("plan")
        self.plan.set_text(plan.title() if plan else "")
        self.plan.set_visible(bool(plan))

        stale = p.get("fetched_at") and time.time() - p["fetched_at"] > stale_s
        src = p.get("source")
        prefix = "live · " if src == "live" else "cached · " if src == "cache" and self.key == "claude" else "as of "
        self.asof.set_text((prefix + fmt_when(p["fetched_at"])) if p.get("fetched_at") else "no data")
        ctx = self.asof.get_style_context()
        (ctx.add_class if stale else ctx.remove_class)("au-stale")
        self.asof.set_tooltip_text(
            f"Older than {stale_s // 60} min — shown as last reported"
            if stale else "When the provider last reported these numbers"
        )

        wins = self.windows[:2]
        targets = [w.get("remaining") for w in wins] + [None] * (2 - len(wins))
        expired = [bool(w.get("expired")) for w in wins] + [False] * (2 - len(wins))
        self.rings.set_targets(targets, expired)

        known = [w for w in self.windows if w.get("remaining") is not None]
        worst = min(known, key=lambda w: w["remaining"]) if known else None
        self.big.set_text(f"{worst['remaining']:.0f}%" if worst else "—")
        self.big_sub.set_text(f"left · {worst['label']} limit" if worst else "no active limit data")

        for c in self.legend.get_children():
            self.legend.remove(c)
        self._countdowns = []
        for i, w in enumerate(self.windows):
            wbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
            top = Gtk.Box(spacing=6)
            sw = _label("●", "au-swatch", f"au-swatch-{min(i, 1)}")
            sw.set_valign(Gtk.Align.CENTER)
            top.pack_start(sw, False, False, 0)
            top.pack_start(_label(w["label"], "au-win-name"), False, False, 0)
            if w.get("expired"):
                val_txt = "resetting"
            elif w.get("remaining") is None:
                val_txt = "unavailable"
            else:
                val_txt = f"{w['remaining']:.0f}% left"
            top.pack_end(_label(val_txt, "au-win-val", xalign=1.0), False, False, 0)
            wbox.pack_start(top, False, False, 0)

            frac = (w["remaining"] / 100.0) if w.get("remaining") is not None else 0.0
            wbox.pack_start(WindowBar(self.key, i, frac, bool(w.get("expired")), self.light), False, False, 0)

            bot = Gtk.Box(spacing=6)
            cd = _label(fmt_left(w.get("resets_at")), "au-meta")
            self._countdowns.append((cd, w.get("resets_at")))
            bot.pack_start(cd, False, False, 0)
            if w.get("used") is not None and not w.get("expired"):
                bot.pack_end(_label(f"{w['used']:.0f}% used", "au-meta", xalign=1.0), False, False, 0)
            wbox.pack_start(bot, False, False, 0)
            self.legend.pack_start(wbox, False, False, 0)

        for c in self.facts.get_children():
            self.facts.remove(c)
        tok = p.get("tokens_today")
        if tok:
            if self.key == "claude":
                detail = (
                    f"out {fmt_tokens(tok['output'])} · in {fmt_tokens(tok['input'])} · "
                    f"cache {fmt_tokens(tok['cache_read'] + tok['cache_write'])}"
                )
            else:
                detail = (
                    f"out {fmt_tokens(tok['output'])} · in {fmt_tokens(tok['input'])} · "
                    f"cached {fmt_tokens(tok['cached_input'])}"
                )
            self._fact("Tokens today", f"{fmt_tokens(tok['total'])}", detail)

        s = p.get("session")
        if s:
            bits = []
            if s.get("model"):
                m = re.sub(r"(?<=\d)-(?=\d)", ".", s["model"].replace("claude-", ""))
                bits.append(m.replace("-", " ").title() if "-" in m else m)
            if s.get("cwd"):
                bits.append(os.path.basename(s["cwd"]) or s["cwd"])
            if s.get("messages"):
                bits.append(f"{s['messages']} msgs")
            state = "active now" if s.get("active") else "last active " + fmt_when(s.get("last_activity"))
            self._fact("Session", state, " · ".join(bits) or None, active_dot=bool(s.get("active")))
        elif not tok:
            self._fact("Session", "no activity today", None)

        err = p.get("error")
        live_err = p.get("live_error") if self.key in ("claude", "antigravity") else None
        if err:
            self.err.set_text(f"Last refresh failed: {err}")
        elif live_err == "rate_limited":
            at = p.get("live_retry_at")
            when = time.strftime("%H:%M", time.localtime(at)) if at else "soon"
            if self.key == "claude":
                src_msg = "last live numbers" if p.get("source") == "live" else "Claude Code's cache"
                self.err.set_text(f"Live paused (rate limit) · resumes {when} ({src_msg})")
            else:
                self.err.set_text(f"Live paused (rate limit) · resumes {when}")
        elif live_err:
            if self.key == "claude":
                self.err.set_text(f"Live unavailable ({live_err}) · showing cache")
            else:
                self.err.set_text(f"Live unavailable ({live_err})")
        else:
            self.err.set_text("")
        self.err.set_visible(bool(err or live_err))
        self.show_all()

    def _fact(self, key, value, detail, active_dot=False):
        row = Gtk.Box(spacing=8)
        row.pack_start(_label(key, "au-fact-key"), False, False, 0)
        row.pack_start(Gtk.Box(), True, True, 0)
        v = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        val_row = Gtk.Box(spacing=5)
        val_row.set_halign(Gtk.Align.END)
        if active_dot:
            dot = _label("●", "au-active-dot")
            dot.set_valign(Gtk.Align.CENTER)
            val_row.pack_start(dot, False, False, 0)
        val_row.pack_start(_label(value, "au-fact-val", xalign=1.0), False, False, 0)
        v.pack_start(val_row, False, False, 0)
        if detail:
            v.pack_start(_label(detail, "au-meta", xalign=1.0, ellipsize=True, max_chars=36), False, False, 0)
        row.pack_start(v, False, False, 0)
        self.facts.pack_start(row, False, False, 0)

    def tick(self):
        for lbl, ts in getattr(self, "_countdowns", []):
            lbl.set_text(fmt_left(ts))


# ---- popup --------------------------------------------------------------------
class UsagePopup(Gtk.Window):
    def __init__(self, on_closed, provider=None):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.on_closed = on_closed
        self.filter_provider = provider if provider in PROVIDERS else None
        self.pinned = False
        self.cards = {}
        self.tab_btns = {}
        self.tab_pcts = {}
        self.state = None
        self.light = self._is_light()

        self.get_style_context().add_class("au-window")
        self.set_decorated(False)
        visual = self.get_screen().get_rgba_visual()
        if visual:
            self.set_visual(visual)
        self.set_app_paintable(True)
        GtkLayerShell.init_for_window(self)
        GtkLayerShell.set_namespace(self, "ai-usage-popup")
        GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
        for e in (GtkLayerShell.Edge.TOP, GtkLayerShell.Edge.RIGHT,
                  GtkLayerShell.Edge.BOTTOM, GtkLayerShell.Edge.LEFT):
            GtkLayerShell.set_anchor(self, e, True)
        GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.ON_DEMAND)
        self.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        self.connect("button-press-event", self._on_outside_click)
        self.connect("key-press-event", self._on_key)
        self.connect("realize", self._load_css)

        self._root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        ctx = self._root.get_style_context()
        ctx.add_class("au-panel")
        ctx.add_class("au-light" if self.light else "au-dark")
        self._root.set_halign(Gtk.Align.END)
        self._root.set_valign(Gtk.Align.START)
        self._root.set_size_request(WIDTH, -1)
        self.add(self._root)
        self._build()
        self._reload()
        self._watch = Gio.File.new_for_path(str(STATE_FILE)).monitor_file(Gio.FileMonitorFlags.NONE, None)
        self._watch.connect("changed", lambda *_: GLib.idle_add(self._reload))
        GLib.timeout_add_seconds(1, self._tick)
        self._poke_daemon()

    @staticmethod
    def _is_light():
        try:
            out = subprocess.run(
                ["gsettings", "get", "org.gnome.desktop.interface", "color-scheme"],
                capture_output=True, text=True, timeout=1,
            ).stdout
            return "light" in out
        except Exception:
            return False

    def _load_css(self, *_):
        provider = Gtk.CssProvider()
        try:
            provider.load_from_path(CSS_PATH)
        except GLib.Error as e:
            print(f"styles.css failed to load: {e}", file=sys.stderr)
        Gtk.StyleContext.add_provider_for_screen(
            Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )

    def show_animated(self):
        config_dir = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
        scripts = config_dir / "sway/waybar/scripts"
        if os.environ.get("SWAYSOCK") and (scripts / "popup_motion.py").is_file():
            sys.path.insert(0, str(scripts))
            from popup_motion import show_at_button
            show_at_button(self, self._root, BAR_HEIGHT, 10, anchor_key=self.filter_provider)
            return
        animations.show_at_pointer(self, self._root, BAR_HEIGHT, GAP, anchor_key=self.filter_provider)

    # ---- layout ---------------------------------------------------------------
    def _build(self):
        head = Gtk.Box(spacing=6)
        head.get_style_context().add_class("au-head")
        t = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        t.pack_start(_label("AI Usage", "au-title"), False, False, 0)
        sub_row = Gtk.Box(spacing=5)
        self.status_dot = _label("●", "au-live-dot")
        self.status_dot.set_valign(Gtk.Align.CENTER)
        self.updated = _label("", "au-meta")
        sub_row.pack_start(self.status_dot, False, False, 0)
        sub_row.pack_start(self.updated, False, False, 0)
        t.pack_start(sub_row, False, False, 0)
        head.pack_start(t, True, True, 0)

        self.pin_btn = _icon_button("󰐃", "Keep open (P)", self._toggle_pin)
        self.settings_btn = _icon_button("󰒓", "Settings (S)", self._toggle_settings)
        close_btn = _icon_button("󰅖", "Close (Esc)", self.close_popup, "au-close-btn")
        actions = Gtk.Box(spacing=2)
        actions.get_style_context().add_class("au-actions-pill")
        actions.set_valign(Gtk.Align.CENTER)
        for w in (_icon_button("󰑐", "Refresh (R)", self._refresh), self.pin_btn,
                  self.settings_btn, close_btn):
            actions.pack_start(w, False, False, 0)
        head.pack_start(actions, False, False, 0)
        self._root.pack_start(head, False, False, 0)

        # Segmented provider tabs
        tabs = Gtk.Box(spacing=3)
        tabs.set_homogeneous(False)
        tabs.get_style_context().add_class("au-tabs")
        for key, label in ((None, "All"), ("claude", "Claude"), ("codex", "Codex"), ("antigravity", "Antigravity")):
            btn = Gtk.Button()
            btn.get_style_context().add_class("au-tab")
            inner = Gtk.Box(spacing=5)
            inner.set_halign(Gtk.Align.CENTER)
            if key:
                dot = _label("●", "au-tab-dot", f"au-{key}")
                dot.set_valign(Gtk.Align.CENTER)
                inner.pack_start(dot, False, False, 0)
            inner.pack_start(Gtk.Label(label=label), False, False, 0)
            if key:
                pct = _label("", "au-tab-pct")
                pct.set_no_show_all(True)
                inner.pack_start(pct, False, False, 0)
                self.tab_pcts[key] = pct
            btn.add(inner)
            btn.connect("clicked", lambda _b, k=key: self._select_provider(k))
            self.tab_btns[key] = btn
            tabs.pack_start(btn, key is not None, key is not None, 0)
        self._root.pack_start(tabs, False, False, 0)

        # Settings drawer
        self.settings = Gtk.Revealer()
        self.settings.set_transition_type(Gtk.RevealerTransitionType.SLIDE_DOWN)
        sbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        sbox.get_style_context().add_class("au-card")
        sbox.get_style_context().add_class("au-settings")
        self.switches = {}
        for key, text in (("show_claude", "Show Claude Code"), ("show_codex", "Show Codex"),
                          ("show_antigravity", "Show Antigravity"),
                          ("claude_live", "Live Claude data (Claude Code login)"),
                          ("antigravity_live", "Live Antigravity data (agy login)"),
                          ("notifications", "Low-usage alerts (20% / 5%)")):
            row = Gtk.Box(spacing=8)
            row.pack_start(_label(text, "au-win-name"), True, True, 0)
            sw = Gtk.Switch()
            sw.set_valign(Gtk.Align.CENTER)
            sw.connect("notify::active", self._on_setting, key)
            self.switches[key] = sw
            row.pack_end(sw, False, False, 0)
            sbox.pack_start(row, False, False, 0)
        links = Gtk.Box(spacing=6)
        for text, path in (("~/.claude", os.path.expanduser("~/.claude")),
                           ("~/.codex", os.path.expanduser("~/.codex")),
                           ("~/.gemini", os.path.expanduser("~/.gemini/antigravity-cli")),
                           ("config.json", str(config.CONFIG_FILE))):
            b = Gtk.Button(label=text)
            b.get_style_context().add_class("au-link")
            b.connect("clicked", lambda _b, p=path: self._open(p))
            links.pack_start(b, False, False, 0)
        sbox.pack_start(links, False, False, 0)
        self.settings.add(sbox)
        self._root.pack_start(self.settings, False, False, 0)

        # Scrollable cards area (useful when "All" shows 3 cards)
        self.scroll = Gtk.ScrolledWindow()
        self.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroll.set_propagate_natural_height(True)
        self.scroll.set_max_content_height(600)
        self.cards_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        self.scroll.add(self.cards_box)
        self._root.pack_start(self.scroll, False, False, 0)

        self.empty_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.empty_card.get_style_context().add_class("au-card")
        self.empty_card.set_no_show_all(True)
        self.empty = _label("No usage data yet.", "au-win-name", xalign=0.0, wrap=True)
        self.empty_sub = _label("", "au-meta", xalign=0.0, wrap=True)
        empty_actions = Gtk.Box(spacing=6)
        retry_btn = Gtk.Button(label="󰑐  Retry")
        retry_btn.get_style_context().add_class("au-link")
        retry_btn.connect("clicked", lambda *_: self._refresh())
        self.empty_folder_btn = Gtk.Button(label="󰉋  Data folder")
        self.empty_folder_btn.get_style_context().add_class("au-link")
        self.empty_folder_btn.connect("clicked", lambda *_: self._open(self._empty_dir))
        empty_actions.pack_start(retry_btn, False, False, 0)
        empty_actions.pack_end(self.empty_folder_btn, False, False, 0)
        self.empty_card.pack_start(self.empty, False, False, 0)
        self.empty_card.pack_start(self.empty_sub, False, False, 0)
        self.empty_card.pack_start(empty_actions, False, False, 0)
        self._empty_dir = None
        self._root.pack_start(self.empty_card, False, False, 0)

    # ---- data -----------------------------------------------------------------
    def _select_provider(self, key):
        self.filter_provider = key
        try:
            with open(PROVIDER_PATH, "w") as f:
                f.write(key or "all")
        except OSError:
            pass
        self._reload()

    def _update_tabs(self):
        providers = (self.state or {}).get("providers") or {}
        for k, btn in self.tab_btns.items():
            ctx = btn.get_style_context()
            (ctx.add_class if k == self.filter_provider else ctx.remove_class)("au-tab-active")
            if k in self.tab_pcts:
                p = providers.get(k) or {}
                known = [w for w in (p.get("windows") or []) if w.get("remaining") is not None]
                worst = min(known, key=lambda w: w["remaining"]) if known else None
                lbl = self.tab_pcts[k]
                if worst:
                    lbl.set_text(f"{worst['remaining']:.0f}%")
                    lbl.show()
                else:
                    lbl.hide()

    def _reload(self):
        try:
            self.state = json.loads(STATE_FILE.read_text())
        except (OSError, ValueError):
            self.state = None
        cfg = config.load()
        for key, sw in self.switches.items():
            sw.handler_block_by_func(self._on_setting)
            sw.set_active(bool(cfg.get(key)))
            sw.handler_unblock_by_func(self._on_setting)
        self._update_tabs()
        stale_s = cfg.get("stale_after_minutes", 180) * 60
        shown = 0
        targets = (self.filter_provider,) if self.filter_provider else PROVIDERS
        for key in PROVIDERS:
            p = ((self.state or {}).get("providers") or {}).get(key) or {}
            visible = key in targets and cfg.get(f"show_{key}", True) and p.get("available")
            if visible:
                card = self.cards.get(key)
                if card is None:
                    card = self.cards[key] = Card(key, self.light, self._open)
                    self.cards_box.pack_start(card, False, False, 0)
                card.update(p, stale_s)
                card.show()
                shown += 1
            elif key in self.cards:
                self.cards[key].hide()
        self.scroll.set_visible(shown > 0)
        if shown == 0:
            if self.filter_provider:
                p = ((self.state or {}).get("providers") or {}).get(self.filter_provider) or {}
                err = p.get("live_error") or p.get("error")
                self._empty_dir = p.get("data_dir")
                self.empty.set_text(f"{TITLE[self.filter_provider]} has no usage data yet.")
                self.empty_sub.set_text(err if err else "Start a session and it appears here.")
            else:
                self._empty_dir = None
                self.empty.set_text("No Claude Code, Codex, or Antigravity usage data yet.")
                self.empty_sub.set_text("Start a session and it appears here.")
            self.empty_folder_btn.set_visible(bool(self._empty_dir))
            self.empty_card.show_all()
            self.empty_folder_btn.set_visible(bool(self._empty_dir))
        else:
            self.empty_card.hide()
        self._tick()
        return False

    @staticmethod
    def _daemon_pid():
        """The monitor's pid, only if that process really is the monitor."""
        try:
            with open(DAEMON_PID) as f:
                pid = int(f.read().strip())
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                return pid if b"daemon.py" in f.read() else None
        except (OSError, ValueError):
            return None

    def _signal_daemon(self):
        pid = self._daemon_pid()
        if pid is None:
            return False
        try:
            os.kill(pid, signal.SIGUSR1)
            return True
        except OSError:
            return False

    def _daemon_alive(self):
        return self._daemon_pid() is not None

    def _tick(self):
        upd = (self.state or {}).get("updated")
        ctx = self.updated.get_style_context()
        dctx = self.status_dot.get_style_context()
        if not self._daemon_alive():
            self.updated.set_text("Monitor offline — last saved data" if upd else "Monitor offline")
            ctx.add_class("au-stale")
            dctx.add_class("au-stale")
        elif not upd or time.time() - upd > 60:
            self.updated.set_text("Refresh delayed — data may be stale")
            ctx.add_class("au-stale")
            dctx.add_class("au-stale")
        else:
            self.updated.set_text(f"Updated {fmt_ago(upd)}")
            ctx.remove_class("au-stale")
            dctx.remove_class("au-stale")
        for c in self.cards.values():
            c.tick()
        return True

    # ---- actions --------------------------------------------------------------
    def _poke_daemon(self):
        self._signal_daemon()

    def _refresh(self):
        if self._signal_daemon():
            self.updated.set_text("Refreshing…")
        else:
            self.updated.set_text("Monitor not running — systemctl --user start ai-usage")

    def _toggle_pin(self):
        self.pinned = not self.pinned
        ctx = self.pin_btn.get_style_context()
        (ctx.add_class if self.pinned else ctx.remove_class)("au-on")
        self.pin_btn.set_tooltip_text("Pinned - click outside won't close (P)" if self.pinned else "Keep open (P)")

    def _toggle_settings(self):
        rev = not self.settings.get_reveal_child()
        self.settings.set_reveal_child(rev)
        ctx = self.settings_btn.get_style_context()
        (ctx.add_class if rev else ctx.remove_class)("au-on")

    def _on_setting(self, sw, _p, key):
        cfg = config.load()
        cfg[key] = sw.get_active()
        config.save(cfg)
        self._refresh()

    def _open(self, path):
        if path:
            subprocess.Popen(
                ["xdg-open", path],
                start_new_session=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if not self.pinned:
                self.close_popup()

    # ---- events ---------------------------------------------------------------
    def _on_outside_click(self, _w, event):
        if self.pinned:
            return False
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

    def _on_key(self, _w, event):
        k = event.keyval
        if k == Gdk.KEY_Escape:
            self.close_popup()
        elif k in (Gdk.KEY_r, Gdk.KEY_R):
            self._refresh()
        elif k in (Gdk.KEY_p, Gdk.KEY_P):
            self._toggle_pin()
        elif k in (Gdk.KEY_s, Gdk.KEY_S):
            self._toggle_settings()
        elif k == Gdk.KEY_1:
            self._select_provider(None)
        elif k == Gdk.KEY_2:
            self._select_provider("claude")
        elif k == Gdk.KEY_3:
            self._select_provider("codex")
        elif k == Gdk.KEY_4:
            self._select_provider("antigravity")
        else:
            return False
        return True

    def close_popup(self):
        self.destroy()
        self.on_closed()
        return False


def main():
    provider = next((a for a in sys.argv[1:] if a in PROVIDERS), None)
    existing = warm.active_pid(PID_PATH)
    if existing:
        os.kill(existing, signal.SIGUSR1)
        return
    lock_fd = os.open(LOCK_PATH, os.O_CREAT | os.O_RDWR)
    try:
        fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return
    with open(PROVIDER_PATH, "w") as f:
        f.write(provider or "all")

    def quit_app():
        for path in (PID_PATH, PROVIDER_PATH):
            try:
                os.remove(path)
            except FileNotFoundError:
                pass
        warm.finish()

    popup = UsagePopup(quit_app, provider=provider)
    GLib.unix_signal_add(GLib.PRIORITY_HIGH, signal.SIGUSR1, lambda: (popup.close_popup(), GLib.SOURCE_REMOVE)[1])
    warm.present(popup, PID_PATH)
    Gtk.main()


if __name__ == "__main__":
    import warnings
    warnings.filterwarnings("ignore", category=DeprecationWarning)
    warm.serve_or_run(main)
