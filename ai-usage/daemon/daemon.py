#!/usr/bin/env python3
"""AI usage daemon: watches Claude Code / Codex data with inotify (Gio file
monitors), recomputes on change (debounced) and every `tick_seconds` (for
countdowns/staleness only - no directory rescans), writes one state file and
pokes waybar (SIGRTMIN+9) only when the bar text changes. Single instance.

IPC:  state  -> $XDG_RUNTIME_DIR/ai-usage/state.json (atomic writes)
      SIGUSR1 -> immediate full refresh (popup "Refresh" button)
"""
import fcntl
import json
import os
import signal
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)

import warnings  # noqa: E402

import gi  # noqa: E402

warnings.filterwarnings("ignore", category=DeprecationWarning)

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

from common import DAEMON_PID, HOME, RUNTIME, STATE_FILE, WAYBAR_SIGNAL  # noqa: E402
from config import config  # noqa: E402
from collectors.claude.collector import ClaudeCollector, LiveError, fetch_live  # noqa: E402
from common import RUNTIME as _RT  # noqa: E402
from collectors.codex.collector import CodexCollector  # noqa: E402
from notifications import notify  # noqa: E402
import waybar_text  # noqa: E402


class Daemon:
    def __init__(self):
        self.collectors = [ClaudeCollector(), CodexCollector()]
        self.monitors = {}
        self.pending = None
        self.last_bar = None
        self.errors = {}
        self.results = {}
        self.live_next = 0.0         # next scheduled live fetch
        self.live_hold = 0.0         # rate-limited: no fetch at all before this
        self.live_last = 0.0         # last attempt (popup pokes respect MIN_GAP)
        self.live_strikes = 0        # consecutive 429s
        self.live_running = False

    # ---- watching ------------------------------------------------------------
    def watch(self, path, is_dir):
        path = str(path)
        if path in self.monitors or not os.path.exists(path):
            return
        f = Gio.File.new_for_path(path)
        try:
            m = (f.monitor_directory if is_dir else f.monitor_file)(Gio.FileMonitorFlags.NONE, None)
        except GLib.Error:
            return
        m.connect("changed", self.on_change)
        self.monitors[path] = m

    def rewatch(self):
        """(Re)attach monitors - cheap; also picks up new project/day dirs."""
        self.watch(HOME / ".claude.json", False)
        self.watch(HOME, True)        # ~/.claude.json is replaced atomically
        proj = HOME / ".claude/projects"
        self.watch(proj, True)
        if proj.is_dir():
            for d in proj.iterdir():
                if d.is_dir():
                    self.watch(d, True)
        sess = HOME / ".codex/sessions"
        self.watch(sess, True)
        t = time.localtime()
        for sub in (f"{t.tm_year}", f"{t.tm_year}/{t.tm_mon:02d}", f"{t.tm_year}/{t.tm_mon:02d}/{t.tm_mday:02d}"):
            self.watch(sess / sub, True)

    def on_change(self, _m, f, _o, _ev):
        name = f.get_basename() or ""
        if f.get_parent() and f.get_parent().get_path() == str(HOME) and name != ".claude.json":
            return                     # only ~/.claude.json matters in $HOME
        if self.pending is None:
            self.pending = GLib.timeout_add(400, self.refresh)

    # ---- work ------------------------------------------------------------------
    def refresh(self, *_a):
        self.pending = None
        cfg = config.load()
        for c in self.collectors:
            try:
                self.results[c.name] = c.collect()
                self.errors.pop(c.name, None)
            except Exception as e:  # keep last good data, flag it
                self.errors[c.name] = f"{type(e).__name__}: {e}"
        state = {"updated": time.time(), "config": cfg, "errors": self.errors,
                 "providers": {c.name: {**self.results.get(c.name, {}), "title": c.title,
                                        "error": self.errors.get(c.name)} for c in self.collectors}}
        RUNTIME.mkdir(parents=True, exist_ok=True)
        tmp = STATE_FILE.with_suffix(".tmp")
        tmp.write_text(json.dumps(state))
        tmp.replace(STATE_FILE)
        if cfg.get("notifications", True):
            for c in self.collectors:
                r = self.results.get(c.name)
                if r and r.get("available") and cfg.get(f"show_{c.name}", True):
                    notify.check(c.title, c.name, r["windows"], cfg["warn_percent"], cfg["critical_percent"])
        bar = json.dumps(waybar_text.render(state), sort_keys=True)
        if bar != self.last_bar:
            self.last_bar = bar
            subprocess.run(["pkill", f"-RTMIN+{WAYBAR_SIGNAL}", "-x", "waybar"], capture_output=True)
        return False

    # ---- live Claude data (opt-in) ------------------------------------------------
    def _active(self):
        """A Claude session in the last 10 min, or the popup is open."""
        s = (self.results.get("claude") or {}).get("session") or {}
        if s.get("last_activity") and time.time() - s["last_activity"] < 600:
            return True
        try:
            os.kill(int(open(_RT.parent / "ai-usage-popup.pid").read().strip()), 0)
            return True
        except (OSError, ValueError):
            return False

    def live_tick(self):
        cfg = config.load()
        if cfg.get("claude_live", True) and not self.live_running and time.time() >= self.live_next:
            self.live_running = True
            threading.Thread(target=self._live_worker, args=(cfg,), daemon=True).start()
        return True

    # The usage endpoint is shared with Claude Code itself (same login), so be
    # gentle: >= 2 min between calls, and on HTTP 429 obey Retry-After or back
    # off 5 -> 10 -> 20 -> 30 min. A popup open never jumps a back-off.
    MIN_GAP = 120
    MAX_HOLD = 1800

    def _live_worker(self, cfg):
        claude = self.collectors[0]
        now_ = time.time()
        self.live_last = now_
        active = self._active()
        interval = max(self.MIN_GAP, int(cfg.get("live_interval_seconds", 180) if active
                                         else cfg.get("idle_interval_seconds", 600)))
        try:
            claude.live = fetch_live()
            claude.live_error = claude.live_retry_at = None
            self.live_strikes = 0
            self.live_next = now_ + interval
        except LiveError as e:            # message never contains the token
            if e.status == 429:
                self.live_strikes += 1
                wait = min(self.MAX_HOLD, max(e.retry_after or 0, 300 * 2 ** (self.live_strikes - 1)))
                self.live_hold = self.live_next = now_ + wait
                claude.live_error, claude.live_retry_at = "rate_limited", self.live_hold
            else:
                claude.live_error, claude.live_retry_at = str(e), None
                self.live_next = now_ + interval
        self.live_running = False
        GLib.idle_add(self.refresh)

    def _restore_live(self):
        """Keep the last live numbers across a daemon restart (they are only
        percentages + reset times from our own state file - no login data),
        and don't call the endpoint again right away if they are recent."""
        try:
            c = json.load(open(STATE_FILE))["providers"]["claude"]
        except (OSError, ValueError, KeyError, TypeError):
            return
        claude = self.collectors[0]
        if c.get("live_retry_at") and c["live_retry_at"] > time.time():   # still rate-limited
            self.live_hold = self.live_next = c["live_retry_at"]
            claude.live_error, claude.live_retry_at = "rate_limited", c["live_retry_at"]
        if c.get("source") != "live" or not c.get("fetched_at"):
            return
        keys = ("id", "label", "minutes", "used", "resets_at", "severity")
        claude.live = (c["fetched_at"], [{k: w.get(k) for k in keys} for w in c.get("windows") or []])
        self.live_last = c["fetched_at"]
        self.live_next = max(self.live_next, c["fetched_at"] + self.MIN_GAP)

    def live_poke(self):
        """Popup opened / Refresh pressed: fetch soon, but never inside a
        back-off and never more than once per MIN_GAP."""
        now_ = time.time()
        if now_ >= self.live_hold and now_ - self.live_last >= self.MIN_GAP:
            self.live_next = 0.0
        self.live_tick()

    def tick(self):
        self.rewatch()
        self.refresh()
        return True

    def run(self):
        RUNTIME.mkdir(parents=True, exist_ok=True)
        lock = open(DAEMON_PID, "a+")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            print("ai-usage daemon already running", file=sys.stderr)
            return 1
        lock.seek(0)
        lock.truncate()
        lock.write(str(os.getpid()))
        lock.flush()
        config.ensure()
        self._restore_live()
        self.rewatch()
        self.refresh()
        GLib.timeout_add_seconds(int(config.load().get("tick_seconds", 10)), self.tick)
        GLib.timeout_add_seconds(5, self.live_tick)
        self.live_tick()
        # SIGUSR1 (popup open / Refresh): re-read files AND fetch live now
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1,
                             lambda: (self.live_poke(), self.refresh(), True)[2])
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, lambda: (loop.quit(), False)[1])
        loop = GLib.MainLoop()
        loop.run()
        return 0


if __name__ == "__main__":
    sys.exit(Daemon().run())
