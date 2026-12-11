import datetime as dt
import json
import os
from pathlib import Path
import sys
import tempfile
import threading
import unittest
import urllib.parse
import urllib.request
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "core/lib"))
import dmon_account as account  # noqa: E402

NOW = dt.datetime(2026, 12, 8, 13, 0).astimezone()


class Keyring:
    def __init__(self, value=None):
        self.value = value or {}

    def load(self):
        return dict(self.value)

    def save(self, value):
        self.value = value

    def clear(self):
        self.value = {}


def google(url, form=None, token=""):
    if url == account.TOKEN_URL:
        return {"access_token": "a"}
    if url == account.USERINFO_URL:
        return {"name": "Ravi K", "email": "r@example.com"}
    if "calendarList" in url:
        return {"items": [{"id": "me", "primary": True}, {"id": "hidden"},
                          {"id": "broken#x", "selected": True}]}
    if "/calendars/me/" in url:
        soon = (dt.datetime.now().astimezone() + dt.timedelta(hours=2)).isoformat()
        return {"items": [
            {"summary": "Standup", "start": {"dateTime": soon}, "end": {"dateTime": soon}},
            {"summary": "Gone", "status": "cancelled", "start": {"date": "2026-12-09"}},
            {"summary": "No", "start": {"date": "2026-12-09"},
             "attendees": [{"self": True, "responseStatus": "declined"}]}]}
    raise account.AccountError("no access")


class Account(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        patch = mock.patch.object(account, "CACHE_DIR", Path(folder.name) / "account")
        patch.start()
        self.addCleanup(patch.stop)

    def test_sync_caches_privately_and_skips_cancelled_and_declined(self):
        keys = Keyring({"client_id": "i", "client_secret": "s", "refresh_token": "SECRET"})
        data = account.sync(keys, get=google)
        self.assertEqual([e["title"] for e in data["events"]], ["Standup"])
        saved = account.CACHE_DIR / "account.json"
        self.assertEqual(os.stat(saved).st_mode & 0o777, 0o600)
        self.assertNotIn("SECRET", saved.read_text())
        self.assertEqual(account.cached()["email"], "r@example.com")

    def test_sync_without_account_clears_stale_cache(self):
        account._write_private(account.CACHE_DIR / "account.json", b'{"email": "old@x"}')
        with self.assertRaises(account.AccountError):
            account.sync(Keyring(), get=google)
        self.assertEqual(account.cached(), {})

    def test_browser_flow_checks_state_and_uses_pkce(self):
        sent, opened = {}, {}

        def exchange(url, form=None, token=""):
            sent.update(form)
            return {"refresh_token": "r"}

        def browser(url):
            query = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))
            opened.update(query)

            def visit():
                base = query["redirect_uri"]
                try:
                    urllib.request.urlopen(f"{base}/?state=forged&code=evil", timeout=5)
                except OSError:
                    pass
                urllib.request.urlopen(f"{base}/?state={query['state']}&code=good", timeout=5).read()

            threading.Thread(target=visit, daemon=True).start()

        with mock.patch.object(account, "request", exchange):
            account.authorize({"client_id": "i", "client_secret": "s"}, browser, timeout=10)
        self.assertEqual(sent["code"], "good")
        self.assertEqual(opened["code_challenge_method"], "S256")
        self.assertTrue(sent["code_verifier"])
        # Mail is metadata only (sender, subject, unread count): never message text.
        scopes = opened["scope"].split()
        self.assertIn("https://www.googleapis.com/auth/gmail.metadata", scopes)
        for full in ("https://mail.google.com/", "https://www.googleapis.com/auth/gmail.readonly",
                     "https://www.googleapis.com/auth/gmail.modify", "https://www.googleapis.com/auth/drive"):
            self.assertNotIn(full, scopes)

    def test_client_file_must_be_desktop_type(self):
        with tempfile.NamedTemporaryFile("w", suffix=".json") as f:
            json.dump({"web": {"client_id": "i"}}, f)
            f.flush()
            with self.assertRaises(account.AccountError):
                account.read_client(Path(f.name))

    def test_upcoming_days_and_descriptions(self):
        def event(title, start, end, all_day=False):
            return {"title": title, "start": start, "end": end, "allDay": all_day}

        data = {"events": [
            event("Over", "2026-12-08T09:00:00", "2026-12-08T10:00:00"),
            event("Live", "2026-12-08T12:30:00", "2026-12-08T14:00:00"),
            event("Trip", "2026-12-09", "2026-12-11", True)]}
        live, trip = account.upcoming(data, now=NOW)
        self.assertEqual(account.describe(live, NOW), "Now · until 14:00")
        self.assertEqual(account.describe(trip, NOW), "Tomorrow · all day")
        days = account.days_with_events(data)
        self.assertIn(dt.date(2026, 12, 10), days)
        self.assertNotIn(dt.date(2026, 12, 11), days)


if __name__ == "__main__":
    unittest.main()
