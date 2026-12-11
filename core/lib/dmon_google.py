"""Google add-ons for Dmon, on top of dmon_account's sign-in.

Calendar extras (meeting links, free/busy, reminders, Do Not Disturb during
meetings, calendar choice) need nothing beyond read-only Calendar. The rest
use their own permission and run only when Google granted it:

  Tasks              tasks                 list, add, complete
  New events         calendar.events       quick add ("Lunch with Sam Fri 1pm")
  Contacts           contacts.readonly     names, emails, phones for search
  YouTube            youtube.readonly      latest uploads from subscriptions
  Photos             photospicker          pick photos in Google's picker -> wallpapers
  Drive              drive.metadata.ro     recent file names and links (no contents)
  Gmail              gmail.metadata        unread count, sender and subject (no message text)

Everything shown on the desktop is cached in private files under
~/.cache/dmon/account; settings live in ~/.config/dmon/google.json.
"""

from __future__ import annotations

import concurrent.futures
import datetime as dt
import json
import os
from pathlib import Path
import re
import subprocess
import threading
import time
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

import dmon_account as account
from dmon_account import ADDON_SCOPES, AccountError, CALENDAR_API, CACHE_DIR, request

CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "dmon"
SETTINGS_FILE = CONFIG / "google.json"
RUNTIME = Path(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/runtime-{os.getuid()}")
DND_FLAG = RUNTIME / "dmon-meeting-dnd"
STATE_FILE = CACHE_DIR / "watch-state.json"
PHOTOS_DIR = Path.home() / "Pictures/wallpapers/Google Photos"

TASKS_API = "https://tasks.googleapis.com/tasks/v1"
PEOPLE_API = "https://people.googleapis.com/v1"
YOUTUBE_API = "https://www.googleapis.com/youtube/v3"
DRIVE_API = "https://www.googleapis.com/drive/v3"
GMAIL_API = "https://gmail.googleapis.com/gmail/v1/users/me"
PICKER_API = "https://photospicker.googleapis.com/v1"

DEFAULTS = {
    "hidden_calendars": [],      # calendar ids left out of Dmon
    "meeting_reminders": True,
    "reminder_minutes": 5,
    "dnd_in_meetings": True,
    "mail_notifications": True,
}
MEETING_RE = re.compile(r"https://(?:meet\.google\.com/[a-z0-9-]+|[\w.-]*zoom\.us/(?:j|my|w)/[\w?=&./-]+|"
                        r"teams\.microsoft\.com/l/meetup-join/[^\s\"<>]+|[\w.-]*webex\.com/[^\s\"<>]+)", re.I)


# ---------------------------------------------------------------- settings
def settings() -> dict:
    try:
        stored = json.loads(SETTINGS_FILE.read_text())
    except (OSError, ValueError):
        stored = {}
    return {**DEFAULTS, **{k: v for k, v in stored.items() if k in DEFAULTS}}


def save_settings(**changes) -> dict:
    value = {**settings(), **{k: v for k, v in changes.items() if k in DEFAULTS}}
    CONFIG.mkdir(parents=True, exist_ok=True)
    SETTINGS_FILE.write_text(json.dumps(value, indent=2) + "\n")
    return value


def granted(data: dict, addon: str) -> bool:
    return ADDON_SCOPES[addon] in data.get("granted", [])


def missing_addons(data: dict) -> list[str]:
    return [name for name in ADDON_SCOPES if not granted(data, name)]


# ---------------------------------------------------------------- meetings and free/busy
def meeting_link(raw: dict) -> str:
    """Video link of a Calendar event: Meet, Zoom, Teams or Webex."""
    if raw.get("hangoutLink"):
        return raw["hangoutLink"]
    for entry in (raw.get("conferenceData") or {}).get("entryPoints", []):
        if entry.get("entryPointType") == "video" and str(entry.get("uri", "")).startswith("https://"):
            return entry["uri"]
    for text in (raw.get("location", ""), raw.get("description", "")):
        m = MEETING_RE.search(text or "")
        if m:
            return m.group(0).rstrip(".,)")
    return ""


def _timed(events: list) -> list:
    return [e for e in events if not e.get("allDay")]


def current_meeting(data: dict, now: dt.datetime | None = None) -> dict | None:
    now = now or dt.datetime.now().astimezone()
    live = [e for e in _timed(data.get("events", []))
            if account.when(e["start"]) <= now < account.when(e["end"] or e["start"])]
    return live[0] if live else None


def next_meeting(data: dict, now: dt.datetime | None = None, within: dt.timedelta | None = None,
                 with_link: bool = False) -> dict | None:
    now = now or dt.datetime.now().astimezone()
    for event in _timed(data.get("events", [])):
        start = account.when(event["start"])
        if start <= now or (with_link and not event.get("meet")):
            continue
        if within is None or start - now <= within:
            return event
        return None
    return None


def joinable(data: dict, now: dt.datetime | None = None) -> dict | None:
    """The meeting to join now: one in progress, else one starting within 15 minutes."""
    now = now or dt.datetime.now().astimezone()
    live = current_meeting(data, now)
    if live and live.get("meet"):
        return live
    return next_meeting(data, now, dt.timedelta(minutes=15), with_link=True)


def status(data: dict, now: dt.datetime | None = None) -> str:
    """'In Standup until 10:30', 'Free until 14:00 · Design review', 'Free for the rest of today'."""
    now = now or dt.datetime.now().astimezone()
    events = _timed(data.get("events", []))
    live = [e for e in events if account.when(e["start"]) <= now < account.when(e["end"] or e["start"])]
    if live:
        # back-to-back meetings count as one busy block
        end = max(account.when(e["end"]) for e in live)
        for e in events:
            start = account.when(e["start"])
            if end >= start > now:
                end = max(end, account.when(e["end"] or e["start"]))
        return f"In {live[0]['title']} until {end:%H:%M}"
    upcoming = [e for e in events if account.when(e["start"]) > now]
    if upcoming and account.when(upcoming[0]["start"]).date() == now.date():
        nxt = upcoming[0]
        return f"Free until {account.when(nxt['start']):%H:%M} · {nxt['title']}"
    return "Free for the rest of today"


# ---------------------------------------------------------------- tasks
def fetch_tasks(access: str, get=request) -> list:
    lists = get(f"{TASKS_API}/users/@me/lists?maxResults=20", token=access).get("items", [])
    tasks = []
    for item in lists:
        url = f"{TASKS_API}/lists/{urllib.parse.quote(item['id'], safe='')}/tasks?showCompleted=false&maxResults=100"
        for task in get(url, token=access).get("items", []):
            if not task.get("title", "").strip():
                continue
            tasks.append({"id": task["id"], "list": item["id"], "listName": item.get("title", ""),
                          "title": task["title"].strip(), "notes": task.get("notes", ""),
                          "due": task.get("due", ""), "position": task.get("position", "")})
    return sorted(tasks, key=lambda t: (t["due"] or "9999", t["listName"], t["position"]))


def add_task(access: str, title: str, list_id: str = "@default", get=request) -> dict:
    title = title.strip()
    if not title:
        raise AccountError("A task needs a title")
    return get(f"{TASKS_API}/lists/{urllib.parse.quote(list_id, safe='@')}/tasks", token=access,
               body={"title": title})


def complete_task(access: str, list_id: str, task_id: str, get=request) -> dict:
    url = f"{TASKS_API}/lists/{urllib.parse.quote(list_id, safe='')}/tasks/{urllib.parse.quote(task_id, safe='')}"
    return get(url, token=access, body={"status": "completed"}, method="PATCH")


# ---------------------------------------------------------------- calendar write
def quick_add(access: str, text: str, get=request) -> dict:
    """Google's natural-language event creation: 'Lunch with Sam Friday 1pm'."""
    text = text.strip()
    if not text:
        raise AccountError("Describe the event, for example: Lunch with Sam Friday 1pm")
    url = f"{CALENDAR_API}/calendars/primary/events/quickAdd?" + urllib.parse.urlencode({"text": text})
    return get(url, token=access, method="POST")


# ---------------------------------------------------------------- contacts
def fetch_contacts(access: str, get=request) -> list:
    people, token = [], ""
    for _ in range(5):
        query = {"personFields": "names,emailAddresses,phoneNumbers", "pageSize": 1000,
                 "sortOrder": "FIRST_NAME_ASCENDING"}
        if token:
            query["pageToken"] = token
        page = get(f"{PEOPLE_API}/people/me/connections?" + urllib.parse.urlencode(query), token=access)
        for person in page.get("connections", []):
            name = ((person.get("names") or [{}])[0]).get("displayName", "")
            emails = [e["value"] for e in person.get("emailAddresses", []) if e.get("value")]
            phones = [p["value"] for p in person.get("phoneNumbers", []) if p.get("value")]
            if name or emails:
                people.append({"name": name or emails[0], "emails": emails, "phones": phones})
        token = page.get("nextPageToken", "")
        if not token:
            break
    return people


def contacts() -> list:
    try:
        return json.loads((CACHE_DIR / "contacts.json").read_text())
    except (OSError, ValueError):
        return []


def search_contacts(query: str, limit: int = 8) -> list:
    words = query.lower().split()
    found = [c for c in contacts()
             if all(w in f"{c['name']} {' '.join(c['emails'])} {' '.join(c['phones'])}".lower() for w in words)]
    return found[:limit]


# ---------------------------------------------------------------- youtube
def fetch_subscriptions(access: str, get=request) -> list:
    channels, token = [], ""
    for _ in range(4):
        query = {"mine": "true", "part": "snippet", "maxResults": 50, "order": "relevance"}
        if token:
            query["pageToken"] = token
        page = get(f"{YOUTUBE_API}/subscriptions?" + urllib.parse.urlencode(query), token=access)
        for item in page.get("items", []):
            snip = item.get("snippet", {})
            cid = (snip.get("resourceId") or {}).get("channelId")
            if cid:
                channels.append({"id": cid, "title": snip.get("title", "")})
        token = page.get("nextPageToken", "")
        if not token:
            break
    return channels


def _channel_feed(channel: dict) -> list:
    url = "https://www.youtube.com/feeds/videos.xml?" + urllib.parse.urlencode({"channel_id": channel["id"]})
    ns = {"a": "http://www.w3.org/2005/Atom", "yt": "http://www.youtube.com/xml/schemas/2015"}
    try:
        with urllib.request.urlopen(url, timeout=10) as response:
            root = ET.fromstring(response.read(2 * 1024 * 1024))
    except (OSError, ET.ParseError, ValueError):
        return []
    videos = []
    for entry in root.findall("a:entry", ns)[:5]:
        vid = entry.findtext("yt:videoId", "", ns)
        if not vid:
            continue
        videos.append({"id": vid, "title": entry.findtext("a:title", "", ns),
                       "channel": channel["title"], "published": entry.findtext("a:published", "", ns),
                       "link": f"https://www.youtube.com/watch?v={vid}"})
    return videos


def latest_videos(channels: list, days: int = 14, limit: int = 30) -> list:
    cutoff = dt.datetime.now(dt.timezone.utc) - dt.timedelta(days=days)
    videos = []
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        for batch in pool.map(_channel_feed, channels[:150]):
            videos += batch
    fresh = []
    for v in videos:
        try:
            if dt.datetime.fromisoformat(v["published"].replace("Z", "+00:00")) >= cutoff:
                fresh.append(v)
        except ValueError:
            continue
    return sorted(fresh, key=lambda v: v["published"], reverse=True)[:limit]


# ---------------------------------------------------------------- drive
def fetch_drive(access: str, get=request, limit: int = 200) -> list:
    query = {"pageSize": limit, "orderBy": "viewedByMeTime desc", "q": "trashed = false",
             "fields": "files(id,name,mimeType,webViewLink,viewedByMeTime,modifiedTime)"}
    files = get(f"{DRIVE_API}/files?" + urllib.parse.urlencode(query), token=access).get("files", [])
    return [{"id": f["id"], "name": f.get("name", ""), "mime": f.get("mimeType", ""),
             "link": f.get("webViewLink", ""), "viewed": f.get("viewedByMeTime", ""),
             "modified": f.get("modifiedTime", "")} for f in files if f.get("webViewLink")]


def drive_kind(mime: str) -> str:
    return {"application/vnd.google-apps.document": "Doc", "application/vnd.google-apps.spreadsheet": "Sheet",
            "application/vnd.google-apps.presentation": "Slides", "application/vnd.google-apps.folder": "Folder",
            "application/vnd.google-apps.form": "Form", "application/pdf": "PDF"}.get(
        mime, mime.split("/")[-1].split(".")[-1].upper() if mime else "File")


# ---------------------------------------------------------------- gmail (metadata only)
def _header(message: dict, name: str) -> str:
    for h in (message.get("payload") or {}).get("headers", []):
        if h.get("name", "").lower() == name.lower():
            return h.get("value", "")
    return ""


def fetch_mail(access: str, email: str, get=request, recent: int = 8) -> dict:
    inbox = get(f"{GMAIL_API}/labels/INBOX", token=access)
    listing = get(f"{GMAIL_API}/messages?" + urllib.parse.urlencode(
        [("labelIds", "INBOX"), ("labelIds", "UNREAD"), ("maxResults", recent)]), token=access)
    messages = []
    for ref in listing.get("messages", []):
        query = urllib.parse.urlencode([("format", "metadata"), ("metadataHeaders", "From"),
                                        ("metadataHeaders", "Subject")])
        msg = get(f"{GMAIL_API}/messages/{ref['id']}?{query}", token=access)
        sender = _header(msg, "From")
        name = re.sub(r"\s*<[^>]+>\s*$", "", sender).strip().strip('"') or sender
        messages.append({"id": msg.get("id", ref["id"]), "thread": msg.get("threadId", ""),
                         "from": name, "subject": _header(msg, "Subject") or "(no subject)",
                         "time": int(msg.get("internalDate", 0)) // 1000,
                         "link": mail_link(email, msg.get("threadId", ""))})
    return {"unread": inbox.get("messagesUnread", 0), "recent": messages, "checked": time.time()}


def explain_error(text: str) -> tuple[str, str]:
    """Short summary of a stored add-on error and the page that fixes it, if any.

    Google's "API has not been used in project N" message carries the enable link."""
    found = re.search(r"Google: (.+?) has not been used in project \d+ before or it is disabled.*?"
                      r"(https://console\.developers\.google\.com/\S+?)(?=\s|$)", text, re.S)
    if found:
        return f"Turn on {found.group(1)} in your Google Cloud project", found.group(2)
    url = re.search(r"https://\S+", text)
    return text.split(". ")[0][:120], url.group(0).rstrip(".,)") if url else ""


def mail_link(email: str, thread: str = "") -> str:
    base = "https://mail.google.com/mail/u/?" + urllib.parse.urlencode({"authuser": email})
    return f"{base}#inbox/{thread}" if thread else f"{base}#inbox"


# ---------------------------------------------------------------- photos picker
def pick_photos(access: str, show_url, get=request, timeout: float = 900, log=print) -> list[Path]:
    """Open Google's photo picker; download what was picked into the wallpaper folder."""
    session = get(f"{PICKER_API}/sessions", token=access, body={})
    sid = session["id"]
    try:
        show_url(session["pickerUri"] + "/autoclose")
        interval = float(str((session.get("pollingConfig") or {}).get("pollInterval", "5s")).rstrip("s") or 5)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            time.sleep(max(2.0, min(interval, 10.0)))
            state = get(f"{PICKER_API}/sessions/{sid}", token=access)
            if state.get("mediaItemsSet"):
                break
        else:
            raise AccountError("No photos were picked in time")
        items, token = [], ""
        while True:
            query = {"sessionId": sid, "pageSize": 100}
            if token:
                query["pageToken"] = token
            page = get(f"{PICKER_API}/mediaItems?" + urllib.parse.urlencode(query), token=access)
            items += page.get("mediaItems", [])
            token = page.get("nextPageToken", "")
            if not token:
                break
        PHOTOS_DIR.mkdir(parents=True, exist_ok=True)
        saved = []
        for item in items:
            media = item.get("mediaFile") or {}
            if item.get("type") not in (None, "PHOTO") or not media.get("baseUrl"):
                continue
            name = re.sub(r"[^\w.-]+", "_", media.get("filename") or f"{item.get('id', 'photo')}.jpg")
            target = PHOTOS_DIR / name
            req = urllib.request.Request(media["baseUrl"] + "=w3840-h2160",
                                         headers={"Authorization": f"Bearer {access}"})
            try:
                with urllib.request.urlopen(req, timeout=60) as response:
                    target.write_bytes(response.read(80 * 1024 * 1024))
                saved.append(target)
                log(f"  saved {target.name}")
            except OSError as error:
                log(f"  skipped {name}: {error}")
        return saved
    finally:
        try:
            get(f"{PICKER_API}/sessions/{sid}", token=access, method="DELETE")
        except AccountError:
            pass


# ---------------------------------------------------------------- sync of the add-ons
def sync_extras(access: str, data: dict, get=request) -> dict:
    """Fetch every granted add-on; one failing (API not enabled...) never stops the rest."""
    extras, errors = {}, {}
    previous = account.cached()

    def attempt(name, fetch):
        try:
            extras[name] = fetch()
        except AccountError as error:
            errors[name] = str(error)
            if name in previous:
                extras[name] = previous[name]          # keep showing the last good copy

    if granted(data, "tasks"):
        attempt("tasks", lambda: fetch_tasks(access, get))
    if granted(data, "drive"):
        attempt("drive", lambda: fetch_drive(access, get))
    if granted(data, "gmail"):
        attempt("mail", lambda: fetch_mail(access, data.get("email", ""), get))
    if granted(data, "contacts") and _older_than(CACHE_DIR / "contacts.json", 24 * 3600):
        try:
            account._write_private(CACHE_DIR / "contacts.json", json.dumps(fetch_contacts(access, get)).encode())
        except AccountError as error:
            errors["contacts"] = str(error)
    if granted(data, "youtube"):
        if time.time() - (previous.get("youtube") or {}).get("checked", 0) > 3600:
            def youtube():
                subs = fetch_subscriptions(access, get)
                return {"channels": len(subs), "videos": latest_videos(subs), "checked": time.time()}
            attempt("youtube", youtube)
        elif "youtube" in previous:
            extras["youtube"] = previous["youtube"]
    extras["errors"] = errors
    return extras


def _older_than(path: Path, seconds: float) -> bool:
    try:
        return time.time() - path.stat().st_mtime > seconds
    except OSError:
        return True


# ---------------------------------------------------------------- background watcher
def _notify(app: str, title: str, body: str, icon: str, link: str = "", action: str = "Open",
            urgency: str = "normal"):
    """Notification; with a link it gets an action button that opens it (in a thread)."""
    argv = ["notify-send", "-a", app, "-i", icon, "-u", urgency, title, body]

    def run():
        try:
            if link:
                out = subprocess.run(argv + ["-A", f"open={action}"], capture_output=True, text=True,
                                     timeout=600).stdout.strip()
                if out == "open":
                    subprocess.Popen(["xdg-open", link], start_new_session=True,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            else:
                subprocess.run(argv, timeout=10)
        except (OSError, subprocess.TimeoutExpired):
            pass
    threading.Thread(target=run, daemon=True).start()


def _load_state() -> dict:
    try:
        return json.loads(STATE_FILE.read_text())
    except (OSError, ValueError):
        return {}


def _save_state(state: dict):
    account._write_private(STATE_FILE, json.dumps(state).encode())


def set_meeting_dnd(on: bool):
    """Do Not Disturb for meetings; only undoes what it did itself."""
    try:
        modes = subprocess.run(["makoctl", "mode"], capture_output=True, text=True, timeout=3).stdout.split()
    except (OSError, subprocess.TimeoutExpired):
        return
    if on and not DND_FLAG.exists():
        if "do-not-disturb" not in modes:
            subprocess.run(["makoctl", "mode", "-a", "do-not-disturb"], capture_output=True, timeout=3)
            DND_FLAG.write_text("meeting\n")
    elif not on and DND_FLAG.exists():
        DND_FLAG.unlink(missing_ok=True)
        if "do-not-disturb" in modes:
            subprocess.run(["makoctl", "mode", "-r", "do-not-disturb"], capture_output=True, timeout=3)


def watch_tick(state: dict, now: dt.datetime | None = None, sync=None, mail=None) -> dict:
    """One pass of the watcher: sync when stale, reminders, DND, new mail."""
    now = now or dt.datetime.now().astimezone()
    data = account.cached()
    if data and (account.is_stale(data) or not data.get("granted")) and sync:
        try:
            data = sync()
            state.pop("auth_warned", None)
        except AccountError as error:
            if "connect" in str(error) and not state.get("auth_warned"):
                _notify("Dmon", "Google account needs you", str(error), "dialog-warning-symbolic")
                state["auth_warned"] = True
    if not data:
        set_meeting_dnd(False)
        return state
    opts = settings()

    # meeting reminders
    if opts["meeting_reminders"]:
        lead = dt.timedelta(minutes=max(1, int(opts["reminder_minutes"])))
        reminded = set(state.get("reminded", []))
        for event in _timed(data.get("events", [])):
            start = account.when(event["start"])
            key = f"{event.get('id') or event['title']}@{event['start']}"
            if now < start <= now + lead and key not in reminded:
                minutes = max(1, round((start - now).total_seconds() / 60))
                body = f"Starts at {start:%H:%M} (in {minutes} min)"
                if event.get("location") and not event.get("meet"):
                    body += f" · {event['location'].splitlines()[0]}"
                _notify("Google Calendar", event["title"], body, "x-office-calendar-symbolic",
                        event.get("meet") or event.get("link", ""), "Join" if event.get("meet") else "Open",
                        "critical" if event.get("meet") else "normal")
                reminded.add(key)
        state["reminded"] = sorted(reminded)[-200:]

    # Do Not Disturb while a meeting is running
    set_meeting_dnd(bool(opts["dnd_in_meetings"] and current_meeting(data, now)))

    # new mail (sender and subject only)
    if granted(data, "gmail") and opts["mail_notifications"] and mail:
        if time.time() - state.get("mail_checked", 0) >= 120:
            state["mail_checked"] = time.time()
            try:
                box = mail()
            except AccountError:
                box = None
            if box is not None:
                seen = set(state.get("mail_seen", []))
                first_run = "mail_seen" not in state
                fresh = [m for m in box["recent"] if m["id"] not in seen]
                if not first_run:
                    for m in fresh[:3]:
                        _notify("Gmail", m["from"], m["subject"], "mail-unread-symbolic", m["link"])
                    if len(fresh) > 3:
                        _notify("Gmail", f"{len(fresh) - 3} more new emails", f"{box['unread']} unread",
                                "mail-unread-symbolic", mail_link(data.get("email", "")))
                state["mail_seen"] = sorted(seen | {m["id"] for m in box["recent"]})[-300:]
                cache = account.cached()
                if cache:
                    cache["mail"] = box
                    account._write_private(CACHE_DIR / "account.json", json.dumps(cache).encode())
    return state


class Session:
    """Keeps one access token for the watcher (refreshes ~5 min before expiry)."""

    def __init__(self, keyring=None, get=request):
        self.keyring, self.get = keyring, get
        self.token, self.expires = "", 0.0

    def access(self) -> str:
        if not self.token or time.time() > self.expires - 300:
            response = account.refresh(self.keyring, self.get)
            self.token = response["access_token"]
            self.expires = time.time() + float(response.get("expires_in", 3600))
        return self.token


def watch(interval: int = 60):
    """`dmon account watch`: runs for the whole session (single instance)."""
    import fcntl
    lock = open(RUNTIME / "dmon-google-watch.lock", "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return 0
    session = Session()
    state = _load_state()

    def mail():
        data = account.cached()
        return fetch_mail(session.access(), data.get("email", ""))

    try:
        while True:
            try:
                state = watch_tick(state, sync=account.sync, mail=mail)
                _save_state(state)
            except Exception as error:  # never die: log and keep watching
                print(f"dmon account watch: {error}", flush=True)
            time.sleep(interval)
    finally:
        set_meeting_dnd(False)
