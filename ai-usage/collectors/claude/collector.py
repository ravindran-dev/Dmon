"""Claude Code usage collector (local data only).

Plan limits: Claude Code caches the server's own utilization in
~/.claude.json -> cachedUsageUtilization:
    fetchedAtMs                      when Claude Code last fetched it
    utilization.limits[]             kind/group/percent/resets_at/is_active
    utilization.five_hour|seven_day  {utilization, resets_at}   (older shape)
We read ONLY that subtree (never .credentials.json, never the account id) and
never call the network - so the numbers are exactly as fresh as Claude Code's
last fetch, which is reported as `fetched_at`.

Live mode (on by default; "claude_live": false disables it): Claude Code refreshes that cache
only every ~1-2 h, so fetch_live() asks Anthropic directly - the same GET
Claude Code makes (api.anthropic.com/api/oauth/usage) - with the OAuth token
Claude Code already keeps in ~/.claude/.credentials.json. The token is read
into memory for the request only: never copied, stored, logged or refreshed
(Claude Code renews it). Whichever data is newer - live or cache - wins.

Tokens today: ~/.claude/projects/*/*.jsonl assistant messages carry
message.usage; deduplicated by message id, read incrementally.
"""
import json
import os
from pathlib import Path

import time
import urllib.error
import urllib.request

from common import HOME, IncrementalJsonl, now, parse_iso, today_start

CREDENTIALS = HOME / ".claude/.credentials.json"
USAGE_URL = "https://api.anthropic.com/api/oauth/usage"

CLAUDE_JSON = HOME / ".claude.json"
PROJECTS = HOME / ".claude/projects"
DATA_DIR = HOME / ".claude"

# limits[].kind -> (label, window minutes)
KINDS = {
    "session": ("5-hour", 300),
    "weekly_all": ("Weekly", 10080),
    "weekly_opus": ("Weekly · Opus", 10080),
    "weekly_sonnet": ("Weekly · Sonnet", 10080),
}
LEGACY = {"five_hour": ("session", 300), "seven_day": ("weekly_all", 10080),
          "seven_day_opus": ("weekly_opus", 10080), "seven_day_sonnet": ("weekly_sonnet", 10080)}


def parse_utilization(util):
    """Server utilization dict (cache or live) -> windows."""
    windows = []
    if isinstance(util.get("limits"), list) and util["limits"]:
        for lim in util["limits"]:
            kind = lim.get("kind")
            label, minutes = KINDS.get(kind, ((lim.get("group") or kind or "Limit").title(), None))
            windows.append({"id": kind, "label": label, "minutes": minutes,
                            "used": lim.get("percent"), "resets_at": parse_iso(lim.get("resets_at")),
                            "severity": lim.get("severity")})
    else:
        for key, (kind, minutes) in LEGACY.items():
            w = util.get(key)
            if isinstance(w, dict) and w.get("utilization") is not None:
                windows.append({"id": kind, "label": KINDS[kind][0], "minutes": minutes,
                                "used": w.get("utilization"), "resets_at": parse_iso(w.get("resets_at")),
                                "severity": None})
    return windows


class LiveError(Exception):
    """Safe-to-show error (never contains the token). `status` is the HTTP
    code (None for network/login problems); `retry_after` is the server's
    Retry-After in seconds when it sent one (429)."""
    def __init__(self, msg, status=None, retry_after=None):
        super().__init__(msg)
        self.status, self.retry_after = status, retry_after


def fetch_live(timeout=10):
    """GET Anthropic's usage endpoint with Claude Code's existing token.
    Returns (fetched_at, windows). Raises LiveError with a safe message."""
    try:
        with open(CREDENTIALS) as f:
            oauth = (json.load(f) or {}).get("claudeAiOauth") or {}
    except (OSError, ValueError):
        raise LiveError("Claude Code is not signed in") from None
    token, expires = oauth.get("accessToken"), oauth.get("expiresAt")
    if not token:
        raise LiveError("Claude Code is not signed in")
    if expires and expires / 1000 < time.time():
        raise LiveError("login expired - open Claude Code to renew it")
    req = urllib.request.Request(USAGE_URL, headers={
        "Authorization": f"Bearer {token}", "anthropic-beta": "oauth-2025-04-20",
        "Accept": "application/json", "User-Agent": "ai-usage-monitor/1.0"})
    del token, oauth
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            body = json.loads(r.read())
    except urllib.error.HTTPError as e:
        retry = None
        try:
            retry = int(float(e.headers.get("Retry-After") or ""))
        except (TypeError, ValueError):
            pass
        raise LiveError(f"HTTP {e.code}", status=e.code, retry_after=retry) from None
    except (urllib.error.URLError, OSError, ValueError) as e:
        raise LiveError(f"network: {type(e).__name__}") from None
    finally:
        req.headers.clear()
    return time.time(), parse_utilization(body)


class ClaudeCollector:
    name = "claude"
    title = "Claude Code"

    def __init__(self):
        self.reader = IncrementalJsonl()
        self.day = None
        self.msgs = {}            # message id -> usage (today)
        self.sessions = {}        # file -> {cwd, model, last_ts, msgs}
        self._limits_mtime = None
        self._limits = None
        self.live = None           # (fetched_at, windows) from fetch_live()
        self.live_error = None
        self.live_retry_at = None    # when live fetching resumes after a 429

    # ---- plan limits -----------------------------------------------------
    def _read_limits(self):
        try:
            mtime = os.path.getmtime(CLAUDE_JSON)
        except OSError:
            return None
        if mtime == self._limits_mtime:
            return self._limits
        self._limits_mtime = mtime
        try:
            with open(CLAUDE_JSON) as f:
                cache = json.load(f).get("cachedUsageUtilization")
        except (OSError, ValueError):
            cache = None
        if not cache or not isinstance(cache.get("utilization"), dict):
            self._limits = None
            return None
        windows = parse_utilization(cache["utilization"])
        self._limits = {"fetched_at": (cache.get("fetchedAtMs") or 0) / 1000 or None, "windows": windows}
        return self._limits

    # ---- tokens & session -------------------------------------------------
    def _scan_logs(self):
        start = today_start()
        if self.day != start:                       # new day: forget yesterday
            self.day, self.msgs, self.sessions = start, {}, {}
            self.reader = IncrementalJsonl()
        if not PROJECTS.is_dir():
            return
        for proj in PROJECTS.iterdir():
            if not proj.is_dir():
                continue
            for f in proj.glob("*.jsonl"):
                try:
                    if f.stat().st_mtime < start:
                        continue
                except OSError:
                    continue
                for rec in self.reader.new_records(f):
                    ts = parse_iso(rec.get("timestamp"))
                    if ts is None or ts < start:
                        continue
                    s = self.sessions.setdefault(str(f), {"cwd": None, "model": None, "last_ts": 0,
                                                          "msgs": 0, "project": proj.name})
                    s["cwd"] = rec.get("cwd") or s["cwd"]
                    s["last_ts"] = max(s["last_ts"], ts)
                    msg = rec.get("message") if isinstance(rec.get("message"), dict) else {}
                    if rec.get("type") == "assistant" and isinstance(msg.get("usage"), dict):
                        mid = msg.get("id") or rec.get("uuid")
                        if mid not in self.msgs:
                            s["msgs"] += 1
                        self.msgs[mid] = msg["usage"]      # same id repeats per block
                        s["model"] = msg.get("model") or s["model"]

    def collect(self):
        limits = self._read_limits()
        source = "cache"
        if self.live and (not limits or self.live[0] > (limits["fetched_at"] or 0)):
            limits = {"fetched_at": self.live[0], "windows": self.live[1]}
            source = "live"
        self._scan_logs()
        tok = {"input": 0, "output": 0, "cache_write": 0, "cache_read": 0}
        for u in self.msgs.values():
            tok["input"] += int(u.get("input_tokens") or 0)
            tok["output"] += int(u.get("output_tokens") or 0)
            tok["cache_write"] += int(u.get("cache_creation_input_tokens") or 0)
            tok["cache_read"] += int(u.get("cache_read_input_tokens") or 0)
        tok["total"] = sum(tok.values())
        cur = max(self.sessions.values(), key=lambda s: s["last_ts"], default=None)
        session = None
        if cur:
            session = {"cwd": cur["cwd"], "model": cur["model"], "last_activity": cur["last_ts"],
                       "messages": cur["msgs"], "active": now() - cur["last_ts"] < 600}
        installed = CLAUDE_JSON.exists() or DATA_DIR.is_dir()
        return {
            "available": bool(limits and limits["windows"]),
            "source": source if limits else None,
            "live_error": self.live_error,
            "live_retry_at": self.live_retry_at,
            "configured": installed,
            "fetched_at": limits["fetched_at"] if limits else None,
            "windows": finalize(limits["windows"] if limits else [], limits["fetched_at"] if limits else None),
            "tokens_today": tok if self.msgs else None,
            "session": session,
            "data_dir": str(DATA_DIR),
        }


def finalize(windows, as_of):
    """Remaining %, and whether a window has reset since the data was taken
    (then its current usage is UNKNOWN - never assumed to be 0)."""
    t = now()
    out = []
    for w in windows:
        used = w.get("used")
        reset = w.get("resets_at")
        expired = bool(reset and reset <= t and (as_of is None or as_of < reset))
        out.append({**w,
                    "used": None if used is None or expired else float(used),
                    "remaining": None if used is None or expired else max(0.0, 100.0 - float(used)),
                    "expired": expired})
    return out
