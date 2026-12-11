"""Google account for Dmon: profile, calendar and the add-ons in dmon_google.

Sign-in is Google's installed-app flow (browser consent, loopback redirect,
PKCE) with an OAuth client the user creates. The client and refresh token live
in the system keyring. What panels show is cached in private files, so they
can draw without the network or the keyring. Every add-on is optional: the
consent screen lets you untick any of them, and Dmon only uses what was granted.
"""

from __future__ import annotations

import base64
import datetime as dt
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import shutil
import time
import urllib.error
import urllib.parse
import urllib.request

CACHE_DIR = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "dmon/account"
STALE_AFTER = 10 * 60
DAYS_AHEAD = 90

AUTH_URL = "https://accounts.google.com/o/oauth2/v2/auth"
TOKEN_URL = "https://oauth2.googleapis.com/token"
REVOKE_URL = "https://oauth2.googleapis.com/revoke"
USERINFO_URL = "https://openidconnect.googleapis.com/v1/userinfo"
CALENDAR_API = "https://www.googleapis.com/calendar/v3"
CALENDAR_SCOPE = "https://www.googleapis.com/auth/calendar.readonly"
BASE_SCOPES = ("openid", "email", "profile", CALENDAR_SCOPE)
# Optional add-ons (see dmon_google): each is used only when Google granted it.
ADDON_SCOPES = {
    "calendar_write": "https://www.googleapis.com/auth/calendar.events",
    "tasks": "https://www.googleapis.com/auth/tasks",
    "contacts": "https://www.googleapis.com/auth/contacts.readonly",
    "youtube": "https://www.googleapis.com/auth/youtube.readonly",
    "photos": "https://www.googleapis.com/auth/photospicker.mediaitems.readonly",
    "drive": "https://www.googleapis.com/auth/drive.metadata.readonly",
    "gmail": "https://www.googleapis.com/auth/gmail.metadata",
}
SCOPES = BASE_SCOPES + tuple(ADDON_SCOPES.values())

SETUP = """One-time setup (free, about 10 minutes), at https://console.cloud.google.com
  1. Create a project, for example "Dmon".
  2. APIs & Services > Library: enable "Google Calendar API", and for the
     add-ons you want: "Google Tasks API", "People API", "YouTube Data API v3",
     "Google Photos Picker API", "Google Drive API", "Gmail API".
  3. Google Auth Platform > Get started: name the app, choose audience "External".
  4. Google Auth Platform > Audience: "Publish app". (Left in testing,
     Google signs you out every 7 days.)
  5. Google Auth Platform > Clients > Create client > "Desktop app",
     then download its JSON file into ~/Downloads.
  6. Run:  dmon account connect
Google warns that the app is unverified because it is your own: choose
Advanced > Go to Dmon."""


class AccountError(Exception):
    pass


# ---------------------------------------------------------------- keyring
class Keyring:
    def __init__(self):
        import gi
        gi.require_version("Secret", "1")
        from gi.repository import Secret
        self.api = Secret
        self.schema = Secret.Schema.new("org.dmon.Account", Secret.SchemaFlags.NONE,
                                        {"provider": Secret.SchemaAttributeType.STRING})
        self.attributes = {"provider": "google"}

    def load(self) -> dict:
        raw = self.api.password_lookup_sync(self.schema, self.attributes, None)
        return json.loads(raw) if raw else {}

    def save(self, value: dict) -> None:
        if not self.api.password_store_sync(self.schema, self.attributes, self.api.COLLECTION_DEFAULT,
                                            "Dmon Google account", json.dumps(value), None):
            raise AccountError("The system keyring refused to store the sign-in")

    def clear(self) -> None:
        self.api.password_clear_sync(self.schema, self.attributes, None)


# ---------------------------------------------------------------- http
def request(url: str, *, form: dict | None = None, token: str = "", body: dict | None = None,
            method: str | None = None) -> dict:
    """GET by default; form= posts urlencoded, body= sends JSON (POST unless method=)."""
    headers = {"Authorization": f"Bearer {token}"} if token else {}
    data = urllib.parse.urlencode(form).encode() if form is not None else None
    if body is not None:
        data = json.dumps(body).encode()
        headers["Content-Type"] = "application/json"
    if method in ("POST", "PATCH", "PUT") and data is None:
        data = b""
    try:
        with urllib.request.urlopen(urllib.request.Request(url, data=data, headers=headers, method=method),
                                    timeout=20) as response:
            body = response.read(4 * 1024 * 1024)
            return json.loads(body) if body.strip() else {}
    except urllib.error.HTTPError as error:
        try:
            detail = json.loads(error.read(65536))
            error_info = detail.get("error")
            message = (error_info.get("message") if isinstance(error_info, dict)
                       else detail.get("error_description") or error_info)
            code = error_info if isinstance(error_info, str) else ""
        except (ValueError, AttributeError):
            message, code = "", ""
        if code == "invalid_grant":
            raise AccountError("Google ended this sign-in. Run: dmon account connect") from None
        raise AccountError(f"Google: {message or 'HTTP %s' % error.code}") from None
    except (urllib.error.URLError, TimeoutError, OSError) as error:
        raise AccountError(f"No connection to Google ({getattr(error, 'reason', error)})") from None


# ---------------------------------------------------------------- sign-in
def read_client(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        client = data["installed"]
        return {"client_id": client["client_id"], "client_secret": client["client_secret"]}
    except (OSError, ValueError, KeyError, TypeError):
        raise AccountError(f"{path} is not a 'Desktop app' client file from Google") from None


def find_client_file() -> Path | None:
    files = sorted(Path.home().glob("Downloads/client_secret*.json"), key=lambda p: p.stat().st_mtime)
    return files[-1] if files else None


def authorize(client: dict, show_url, timeout: float = 300) -> dict:
    """Run the browser consent and return Google's token response."""
    verifier = secrets.token_urlsafe(64)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    state = secrets.token_urlsafe(24)
    answer: dict = {}

    class Redirect(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            query = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(self.path).query))
            if query.get("state") != state:
                self.send_error(404)
                return
            answer.update(query)
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(b"<p style='font:16px sans-serif'>Done. You can close this tab "
                             b"and return to Dmon.</p>")

        def log_message(self, *_):
            pass

    with http.server.HTTPServer(("127.0.0.1", 0), Redirect) as server:
        redirect = f"http://127.0.0.1:{server.server_port}"
        show_url(AUTH_URL + "?" + urllib.parse.urlencode({
            "client_id": client["client_id"], "redirect_uri": redirect, "response_type": "code",
            "scope": " ".join(SCOPES), "state": state, "code_challenge": challenge,
            "code_challenge_method": "S256", "access_type": "offline", "prompt": "consent"}))
        server.timeout = 1
        deadline = time.monotonic() + timeout
        while not answer and time.monotonic() < deadline:
            server.handle_request()
    if "code" not in answer:
        raise AccountError("Sign-in was cancelled" if answer else "Sign-in timed out")
    return request(TOKEN_URL, form={**client, "code": answer["code"], "code_verifier": verifier,
                                    "grant_type": "authorization_code", "redirect_uri": redirect})


def connect(client_file: Path | None, show_url, keyring=None) -> dict:
    keyring = keyring or Keyring()
    if client_file is None:
        stored = keyring.load()
        if stored.get("client_id"):
            client = {k: stored[k] for k in ("client_id", "client_secret")}
        elif found := find_client_file():
            client = read_client(found)
        else:
            raise AccountError(SETUP)
    else:
        client = read_client(client_file)
    tokens = authorize(client, show_url)
    if not tokens.get("refresh_token"):
        raise AccountError("Google did not return a lasting sign-in. Try again")
    if CALENDAR_SCOPE not in tokens.get("scope", "").split():
        raise AccountError("Calendar access was not ticked on Google's screen. Run connect again")
    forget_cache()
    keyring.save({**client, "refresh_token": tokens["refresh_token"]})
    return sync(keyring)


def disconnect(keyring=None) -> bool:
    """Forget the account here and revoke it at Google. True if revoked."""
    keyring = keyring or Keyring()
    token = keyring.load().get("refresh_token")
    revoked = False
    if token:
        try:
            request(REVOKE_URL, form={"token": token})
            revoked = True
        except AccountError:
            pass
    keyring.clear()
    forget_cache()
    return revoked


# ---------------------------------------------------------------- sync
def _write_private(path: Path, data: bytes) -> None:
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    temporary = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    with open(os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), "wb") as out:
        out.write(data)
    temporary.replace(path)


def forget_cache() -> None:
    for name in ("account.json", "avatar", "contacts.json", "watch-state.json"):
        (CACHE_DIR / name).unlink(missing_ok=True)
    shutil.rmtree(CACHE_DIR / "thumbs", ignore_errors=True)


def _fetch_avatar(url: str) -> None:
    host = urllib.parse.urlsplit(url).hostname or ""
    if not url.startswith("https://") or not host.endswith(".googleusercontent.com"):
        return
    try:
        with urllib.request.urlopen(url.split("=")[0] + "=s192-c", timeout=15) as response:
            _write_private(CACHE_DIR / "avatar", response.read(2 * 1024 * 1024))
    except (OSError, ValueError):
        pass  # the initial is shown instead


def _event(raw: dict, calendar_name: str, calendar: dict | None = None) -> dict | None:
    start, end = raw.get("start") or {}, raw.get("end") or {}
    if raw.get("status") == "cancelled" or not (start.get("dateTime") or start.get("date")):
        return None
    if any(a.get("self") and a.get("responseStatus") == "declined" for a in raw.get("attendees", [])):
        return None
    return {"title": raw.get("summary") or "(No title)", "allDay": "date" in start,
            "start": start.get("dateTime") or start["date"],
            "end": end.get("dateTime") or end.get("date") or "",
            "location": raw.get("location", ""), "link": raw.get("htmlLink", ""),
            "calendar": calendar_name, "id": raw.get("id", ""),
            "calendarId": (calendar or {}).get("id", ""), "color": (calendar or {}).get("backgroundColor", ""),
            "meet": _meeting_link(raw)}


def _meeting_link(raw: dict) -> str:
    from dmon_google import meeting_link
    return meeting_link(raw)


def calendars_of(items: list, hidden: list) -> list:
    return [{"id": c["id"], "name": c.get("summaryOverride") or c.get("summary", ""),
             "color": c.get("backgroundColor", ""), "primary": bool(c.get("primary")),
             "hidden": c["id"] in hidden or not (c.get("selected") or c.get("primary"))}
            for c in items]


def fetch_events(access: str, get=request, now: dt.datetime | None = None, hidden=(), listing=None) -> list:
    now = now or dt.datetime.now().astimezone()
    first = now.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    window = urllib.parse.urlencode({
        "timeMin": first.isoformat(), "timeMax": (now + dt.timedelta(days=DAYS_AHEAD)).isoformat(),
        "singleEvents": "true", "orderBy": "startTime", "maxResults": 250})
    calendars = get(f"{CALENDAR_API}/users/me/calendarList?maxResults=50", token=access).get("items", [])
    if listing is not None:
        listing.extend(calendars)
    events = []
    for item in calendars:
        if not (item.get("selected") or item.get("primary")) or item.get("id") in hidden:
            continue
        url = f"{CALENDAR_API}/calendars/{urllib.parse.quote(item['id'], safe='')}/events?{window}"
        try:
            rows = get(url, token=access).get("items", [])
        except AccountError:
            if item.get("primary"):
                raise
            continue
        name = item.get("summaryOverride") or item.get("summary", "")
        events += filter(None, (_event(row, name, item) for row in rows))
    return sorted(events, key=lambda e: (when(e["start"]), e["title"]))


def refresh(keyring=None, get=request) -> dict:
    """A fresh access token: {'access_token', 'expires_in', 'scope'}."""
    stored = (keyring or Keyring()).load()
    if not stored.get("refresh_token"):
        forget_cache()
        raise AccountError("No Google account connected. Run: dmon account connect")
    return get(TOKEN_URL, form={"client_id": stored["client_id"], "client_secret": stored["client_secret"],
                                "refresh_token": stored["refresh_token"], "grant_type": "refresh_token"})


def access_token(keyring=None, get=request) -> str:
    return refresh(keyring, get)["access_token"]


def sync(keyring=None, get=request) -> dict:
    token = refresh(keyring, get)
    access = token["access_token"]
    granted = token.get("scope", CALENDAR_SCOPE).split()
    who = get(USERINFO_URL, token=access)
    from dmon_google import settings, sync_extras
    hidden = settings()["hidden_calendars"]
    listing: list = []
    data = {"name": who.get("name") or who.get("email", ""), "email": who.get("email", ""),
            "events": fetch_events(access, get, hidden=hidden, listing=listing), "synced": time.time(),
            "granted": granted}
    data["calendars"] = calendars_of(listing, hidden)
    data.update(sync_extras(access, data, get))
    _fetch_avatar(who.get("picture", ""))
    _write_private(CACHE_DIR / "account.json", json.dumps(data).encode())
    return data


# ---------------------------------------------------------------- reading
def cached() -> dict:
    """Last synced account, or {} when none is connected."""
    try:
        data = json.loads((CACHE_DIR / "account.json").read_text(encoding="utf-8"))
        return data if isinstance(data, dict) and data.get("email") else {}
    except (OSError, ValueError):
        return {}


def avatar_path() -> Path | None:
    path = CACHE_DIR / "avatar"
    return path if path.is_file() else None


def is_stale(data: dict) -> bool:
    return bool(data) and time.time() - data.get("synced", 0) > STALE_AFTER


def when(value: str) -> dt.datetime:
    """Event time as a local, timezone-aware datetime."""
    moment = dt.datetime.fromisoformat(value.replace("Z", "+00:00"))
    return moment.astimezone()


def upcoming(data: dict, limit: int = 8, now: dt.datetime | None = None) -> list:
    now = now or dt.datetime.now().astimezone()
    return [e for e in data.get("events", [])
            if when(e["end"] or e["start"]) > now][:limit]


def days_with_events(data: dict) -> dict:
    """{date: [titles]} including every day of multi-day events."""
    days: dict = {}
    for event in data.get("events", []):
        first = when(event["start"])
        last = when(event["end"] or event["start"])
        if last > first:
            last -= dt.timedelta(seconds=1)  # Google's end is exclusive
        day = first.date()
        while day <= last.date() and (day - first.date()).days < 62:
            days.setdefault(day, []).append(event["title"])
            day += dt.timedelta(days=1)
    return days


def describe(event: dict, now: dt.datetime | None = None) -> str:
    """'Today 14:00', 'Tomorrow · all day', 'Fri 12 Dec 09:30', 'Now · until 15:00'."""
    now = now or dt.datetime.now().astimezone()
    start = when(event["start"])
    end = when(event["end"] or event["start"])
    if start <= now < end and not event["allDay"]:
        return f"Now · until {end:%H:%M}"
    delta = (start.date() - now.date()).days
    if start <= now < end:
        delta = 0
    day = {0: "Today", 1: "Tomorrow"}.get(delta, f"{start:%a} {start.day} {start:%b}")
    return f"{day} · all day" if event["allDay"] else f"{day} {start:%H:%M}"
