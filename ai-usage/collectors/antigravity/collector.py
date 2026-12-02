"""Antigravity usage collector (Cloud Code quota + local agy session logs).

Plan/model quotas: asks Google's Cloud Code Assist endpoints
(daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist and
retrieveUserQuotaSummary) using the OAuth token that Antigravity CLI (`agy`)
keeps in ~/.gemini/antigravity-cli/antigravity-oauth-token. The token is read
into memory for the request only: never copied, stored, logged, or refreshed.

Session activity: ~/.gemini/antigravity-cli/history.jsonl and settings.json.
"""
import json
import subprocess
import time
import urllib.error
import urllib.request

from common import HOME, IncrementalJsonl, now, parse_iso, today_start
from collectors.claude.collector import LiveError, finalize

DATA_DIR = HOME / ".gemini/antigravity-cli"
TOKEN_FILE = DATA_DIR / "antigravity-oauth-token"
SETTINGS_FILE = DATA_DIR / "settings.json"
HISTORY_FILE = DATA_DIR / "history.jsonl"
LOAD_URL = "https://daily-cloudcode-pa.googleapis.com/v1internal:loadCodeAssist"
QUOTA_URL = "https://daily-cloudcode-pa.googleapis.com/v1internal:retrieveUserQuotaSummary"
USER_AGENT = "antigravity/2.24.0 linux/amd64"

_LAST_PLAN = None

WINDOW_MAP = {
    "5h": ("5-hour", 300),
    "weekly": ("Weekly", 10080),
}


def _read_keyring_record():
    try:
        res = subprocess.run(
            ["secret-tool", "lookup", "service", "gemini", "username", "antigravity"],
            capture_output=True, text=True, timeout=2,
        )
        if res.returncode == 0 and res.stdout.strip():
            return json.loads(res.stdout) or {}
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    return None


def _load_token_record():
    for attempt in range(2):
        try:
            with open(TOKEN_FILE) as f:
                return json.load(f) or {}
        except (OSError, ValueError):
            if attempt == 0 and TOKEN_FILE.exists():
                time.sleep(0.25)
    return _read_keyring_record()


def _read_access_token():
    data = _load_token_record()
    if data is None:
        raise LiveError("Antigravity is not signed in")
    tok = data.get("token") if isinstance(data.get("token"), dict) else data
    access = tok.get("access_token")
    if not access:
        raise LiveError("Antigravity is not signed in")
    exp = parse_iso(tok.get("expiry"))
    if exp and exp < time.time():
        raise LiveError("login expired - open agy to renew it")
    return access


def _current_model():
    try:
        return json.loads(SETTINGS_FILE.read_text()).get("model")
    except (OSError, ValueError):
        return None


def _pick_group(groups, current_model):
    """Select the quota group matching the user's active Antigravity model."""
    if not groups:
        return None
    m = (current_model or "").lower()
    want_partner = any(k in m for k in ("claude", "gpt", "opus", "sonnet"))
    for g in groups:
        name = (g.get("displayName") or "").lower()
        is_partner = "claude" in name or "gpt" in name
        if want_partner == is_partner:
            return g
    return groups[0]


def parse_quota_summary(body, current_model=None):
    """retrieveUserQuotaSummary response -> [5-hour, Weekly] windows for active model."""
    group = _pick_group(body.get("groups") or [], current_model)
    if not group:
        return []
    windows = []
    for b in group.get("buckets") or []:
        win = b.get("window")
        label, minutes = WINDOW_MAP.get(win, (b.get("displayName") or win or "Limit", None))
        reset = parse_iso(b.get("resetTime"))
        frac = b.get("remainingFraction")
        if frac is None:
            if reset is None:
                continue
            frac = 0.0
        # When weekly is exhausted, 5h is marked disabled (remainingFraction=1); reflect 0% if disabled due to exhausted weekly?
        # Keep provider's own fraction unless disabled is explicitly flagged with no real capacity.
        used = max(0.0, min(100.0, (1.0 - float(frac)) * 100.0))
        windows.append({
            "id": b.get("bucketId") or win,
            "label": label,
            "minutes": minutes,
            "used": used,
            "resets_at": reset,
            "severity": None,
        })
    windows.sort(key=lambda w: w["minutes"] or 999999)  # 5-hour outer, Weekly inner
    return windows


def _post_json(url, payload, headers, timeout):
    req = urllib.request.Request(url, data=json.dumps(payload).encode(), headers=headers, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return json.loads(r.read())
    finally:
        req.headers.clear()


def fetch_live(timeout=10):
    """POST Cloud Code loadCodeAssist + retrieveUserQuotaSummary with agy's token.
    Returns (fetched_at, windows). Raises LiveError with a safe message."""
    global _LAST_PLAN
    token = _read_access_token()
    headers = {
        "Authorization": f"Bearer {token}",
        "Content-Type": "application/json",
        "Accept": "application/json",
        "User-Agent": USER_AGENT,
    }
    del token
    try:
        project = ""
        try:
            lca = _post_json(
                LOAD_URL,
                {"metadata": {"ideType": "IDE_UNSPECIFIED", "platform": "PLATFORM_UNSPECIFIED", "pluginType": "GEMINI"}},
                headers,
                timeout,
            )
            project = lca.get("cloudaicompanionProject") or ""
            tier = lca.get("paidTier") or lca.get("currentTier") or {}
            _LAST_PLAN = tier.get("name") or _LAST_PLAN
        except urllib.error.HTTPError:
            pass
        body = _post_json(QUOTA_URL, {"project": project} if project else {}, headers, timeout)
    except urllib.error.HTTPError as e:
        retry = None
        try:
            retry = int(float(e.headers.get("Retry-After") or ""))
        except (TypeError, ValueError):
            pass
        if e.code in (401, 403):
            raise LiveError("login expired - open agy to renew it", status=e.code) from None
        raise LiveError(f"HTTP {e.code}", status=e.code, retry_after=retry) from None
    except (urllib.error.URLError, OSError, ValueError) as e:
        raise LiveError(f"network: {type(e).__name__}") from None
    finally:
        headers.clear()
    return time.time(), parse_quota_summary(body, _current_model())


class AntigravityCollector:
    name = "antigravity"
    title = "Antigravity"

    def __init__(self):
        self.reader = IncrementalJsonl()
        self.day = None
        self.sessions = {}
        self.live = None           # (fetched_at, windows)
        self.live_error = None
        self.live_retry_at = None

    def _scan_history(self):
        start = today_start()
        if self.day != start:
            self.day = start
            self.sessions = {}
            self.reader = IncrementalJsonl()
        if not HISTORY_FILE.is_file():
            return
        for rec in self.reader.new_records(HISTORY_FILE):
            ts_ms = rec.get("timestamp")
            if not ts_ms:
                continue
            ts = float(ts_ms) / 1000.0
            if ts < start:
                continue
            cid = rec.get("conversationId") or "default"
            s = self.sessions.setdefault(cid, {"cwd": None, "last_ts": 0.0, "msgs": 0})
            s["cwd"] = rec.get("workspace") or s["cwd"]
            s["last_ts"] = max(s["last_ts"], ts)
            if rec.get("type") != "slash_command":
                s["msgs"] += 1

    def collect(self):
        self._scan_history()
        cur = max(self.sessions.values(), key=lambda s: s["last_ts"], default=None)
        session = None
        if cur:
            session = {
                "cwd": cur["cwd"],
                "model": _current_model(),
                "last_activity": cur["last_ts"],
                "messages": cur["msgs"],
                "active": now() - cur["last_ts"] < 600,
            }
        limits = {"fetched_at": self.live[0], "windows": self.live[1]} if self.live else None
        return {
            "available": bool((limits and limits["windows"]) or session),
            "source": "live" if limits else None,
            "plan": _LAST_PLAN,
            "live_error": self.live_error,
            "live_retry_at": self.live_retry_at,
            "configured": DATA_DIR.is_dir() and (TOKEN_FILE.is_file() or bool(self.live) or _load_token_record() is not None),
            "fetched_at": limits["fetched_at"] if limits else None,
            "windows": finalize(limits["windows"] if limits else [], limits["fetched_at"] if limits else None),
            "tokens_today": None,
            "session": session,
            "data_dir": str(DATA_DIR),
        }
