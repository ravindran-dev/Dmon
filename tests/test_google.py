"""Google add-ons (dmon_google) against a fake Google: no network, no keyring."""
import datetime as dt
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "core/lib"))
import dmon_account as account  # noqa: E402
import dmon_google as google  # noqa: E402

TZ = dt.datetime.now().astimezone().tzinfo
NOW = dt.datetime(2026, 12, 8, 10, 0, tzinfo=TZ)
ALL = " ".join(account.SCOPES)


def iso(hour, minute=0, day=8):
    return dt.datetime(2026, 12, day, hour, minute, tzinfo=TZ).isoformat()


class Keyring:
    def load(self):
        return {"client_id": "i", "client_secret": "s", "refresh_token": "r"}


class FakeGoogle:
    """Answers the endpoints Dmon uses and records what was sent."""

    def __init__(self, scope=ALL):
        self.scope, self.calls = scope, []

    def __call__(self, url, form=None, token="", body=None, method=None):
        self.calls.append((method or ("POST" if form or body is not None else "GET"), url, body))
        if url == account.TOKEN_URL:
            return {"access_token": "a", "expires_in": 3600, "scope": self.scope}
        if url == account.USERINFO_URL:
            return {"name": "Ravi", "email": "r@example.com"}
        if "calendarList" in url:
            return {"items": [{"id": "me", "primary": True, "summary": "Ravi", "backgroundColor": "#4285f4"},
                              {"id": "team", "selected": True, "summary": "Team", "backgroundColor": "#0b8043"}]}
        if "/calendars/me/events?" in url:
            return {"items": [
                {"id": "e1", "summary": "Standup", "start": {"dateTime": iso(10)}, "end": {"dateTime": iso(10, 15)},
                 "hangoutLink": "https://meet.google.com/abc-defg-hij"},
                {"id": "e2", "summary": "Design review", "start": {"dateTime": iso(14)},
                 "end": {"dateTime": iso(15)},
                 "description": "Join: https://acme.zoom.us/j/123456789?pwd=x thanks"}]}
        if "/calendars/team/events?" in url:
            return {"items": [{"id": "t1", "summary": "Team lunch", "start": {"dateTime": iso(12)},
                               "end": {"dateTime": iso(13)}}]}
        if "quickAdd" in url:
            return {"id": "new", "summary": "Lunch with Sam"}
        if url.endswith("/users/@me/lists?maxResults=20"):
            return {"items": [{"id": "L1", "title": "My Tasks"}]}
        if "/lists/L1/tasks?" in url:
            return {"items": [{"id": "T2", "title": "Later", "position": "2"},
                              {"id": "T1", "title": "Pay rent", "due": "2026-12-09T00:00:00.000Z", "position": "1"},
                              {"id": "T3", "title": "  ", "position": "3"}]}
        if "/tasks" in url and (body is not None):
            return {"id": "T9", **body}
        if "people/me/connections" in url:
            return {"connections": [{"names": [{"displayName": "Sam Lee"}],
                                     "emailAddresses": [{"value": "sam@example.com"}],
                                     "phoneNumbers": [{"value": "+91 98765 43210"}]}]}
        if "youtube/v3/subscriptions" in url:
            return {"items": [{"snippet": {"title": "Chan", "resourceId": {"channelId": "UC1"}}}]}
        if "drive/v3/files" in url:
            return {"files": [{"id": "d1", "name": "Plan", "mimeType": "application/vnd.google-apps.document",
                               "webViewLink": "https://docs.google.com/document/d/d1"}]}
        if url.endswith("/labels/INBOX"):
            return {"messagesUnread": 3}
        if "/messages?" in url:
            return {"messages": [{"id": "m1"}]}
        if "/messages/m1?" in url:
            return {"id": "m1", "threadId": "th1", "internalDate": "1765180800000",
                    "payload": {"headers": [{"name": "From", "value": '"Asha" <asha@example.com>'},
                                            {"name": "Subject", "value": "Invoice"}]}}
        raise AssertionError(f"unexpected request {url}")


class Google(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        patches = [mock.patch.object(account, "CACHE_DIR", root / "cache"),
                   mock.patch.object(google, "CACHE_DIR", root / "cache"),
                   mock.patch.object(google, "SETTINGS_FILE", root / "google.json"),
                   mock.patch.object(google, "CONFIG", root),
                   mock.patch.object(google, "STATE_FILE", root / "cache/state.json"),
                   mock.patch.object(google, "DND_FLAG", root / "dnd"),
                   mock.patch.object(google, "latest_videos", lambda subs: [{"id": "v", "title": "New video",
                                                                             "channel": "Chan"}]),
                   mock.patch.object(account, "_fetch_avatar", lambda url: None)]
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        self.addCleanup(self.tmp.cleanup)

    def test_sync_gathers_every_granted_addon(self):
        fake = FakeGoogle()
        data = account.sync(Keyring(), fake)
        self.assertEqual([e["title"] for e in data["events"]], ["Standup", "Team lunch", "Design review"])
        standup = data["events"][0]
        self.assertEqual(standup["meet"], "https://meet.google.com/abc-defg-hij")
        self.assertEqual(standup["color"], "#4285f4")
        self.assertEqual(data["events"][2]["meet"], "https://acme.zoom.us/j/123456789?pwd=x")
        self.assertEqual([t["title"] for t in data["tasks"]], ["Pay rent", "Later"])   # blank dropped, due first
        self.assertEqual(data["mail"]["unread"], 3)
        self.assertEqual(data["mail"]["recent"][0]["from"], "Asha")
        self.assertIn("#inbox/th1", data["mail"]["recent"][0]["link"])
        self.assertEqual(data["drive"][0]["name"], "Plan")
        self.assertEqual(data["youtube"]["videos"][0]["title"], "New video")
        self.assertEqual(google.search_contacts("sam")[0]["emails"], ["sam@example.com"])
        self.assertEqual(data["errors"], {})
        self.assertEqual(len(data["calendars"]), 2)
        # mail is read as metadata only
        mail_calls = [u for _m, u, _b in fake.calls if "gmail" in u and "/messages/" in u]
        self.assertTrue(all("format=metadata" in u for u in mail_calls))

    def test_ungranted_addons_are_never_called(self):
        fake = FakeGoogle(scope="openid email profile " + account.CALENDAR_SCOPE)
        data = account.sync(Keyring(), fake)
        urls = " ".join(u for _m, u, _b in fake.calls)
        for host in ("tasks.googleapis", "people.googleapis", "youtube", "drive/v3", "gmail"):
            self.assertNotIn(host, urls)
        self.assertEqual(sorted(google.missing_addons(data)), sorted(account.ADDON_SCOPES))

    def test_one_failing_addon_keeps_the_rest(self):
        fake = FakeGoogle()
        original = fake.__call__

        def broken(url, **kw):
            if "tasks.googleapis" in url:
                raise account.AccountError("Google: Tasks API has not been used in project 1")
            return original(url, **kw)
        data = account.sync(Keyring(), broken)
        self.assertIn("tasks", data["errors"])
        self.assertEqual(data["mail"]["unread"], 3)

    def test_hidden_calendars_are_skipped(self):
        google.save_settings(hidden_calendars=["team"])
        data = account.sync(Keyring(), FakeGoogle())
        self.assertNotIn("Team lunch", [e["title"] for e in data["events"]])
        self.assertTrue(next(c for c in data["calendars"] if c["id"] == "team")["hidden"])

    def test_status_join_and_meetings(self):
        data = account.sync(Keyring(), FakeGoogle())
        self.assertEqual(google.status(data, NOW.replace(hour=10, minute=5)), "In Standup until 10:15")
        self.assertEqual(google.status(data, NOW.replace(hour=10, minute=30)), "Free until 12:00 · Team lunch")
        self.assertEqual(google.status(data, NOW.replace(hour=16)), "Free for the rest of today")
        self.assertEqual(google.joinable(data, NOW.replace(hour=10, minute=5))["title"], "Standup")
        self.assertEqual(google.joinable(data, NOW.replace(hour=13, minute=50))["title"], "Design review")
        self.assertIsNone(google.joinable(data, NOW.replace(hour=11)))

    def test_writes_send_the_right_requests(self):
        fake = FakeGoogle()
        google.add_task("a", "Buy milk", get=fake)
        google.complete_task("a", "L1", "T1", get=fake)
        google.quick_add("a", "Lunch with Sam Friday 1pm", get=fake)
        sent = fake.calls
        self.assertEqual(sent[0][0], "POST")
        self.assertTrue(sent[0][1].endswith("/lists/@default/tasks"))
        self.assertEqual(sent[0][2], {"title": "Buy milk"})
        self.assertEqual(sent[1][0], "PATCH")
        self.assertEqual(sent[1][2], {"status": "completed"})
        self.assertEqual(sent[2][0], "POST")
        self.assertIn("quickAdd?text=Lunch+with+Sam+Friday+1pm", sent[2][1])
        with self.assertRaises(account.AccountError):
            google.add_task("a", "   ", get=fake)

    def test_watch_reminds_once_toggles_dnd_and_reports_new_mail(self):
        data = account.sync(Keyring(), FakeGoogle())
        sent, makoctl = [], []
        modes = {"active": "default"}

        def fake_run(argv, **_kw):
            if argv[:2] == ["makoctl", "mode"]:
                makoctl.append(argv)
                if "-a" in argv:
                    modes["active"] = "default do-not-disturb"
                if "-r" in argv:
                    modes["active"] = "default"
                return mock.Mock(stdout=modes["active"], returncode=0)
            return mock.Mock(stdout="", returncode=0)

        with mock.patch.object(google, "_notify", lambda *a, **k: sent.append(a)), \
                mock.patch.object(google.subprocess, "run", fake_run), \
                mock.patch.object(account, "is_stale", lambda d: False):
            state = google.watch_tick({}, NOW.replace(hour=9, minute=56))       # 4 min before standup
            state = google.watch_tick(state, NOW.replace(hour=9, minute=57))
            self.assertEqual([s[1] for s in sent], ["Standup"])                # reminded once
            self.assertEqual(sent[0][4], "https://meet.google.com/abc-defg-hij")
            state = google.watch_tick(state, NOW.replace(hour=10, minute=5))   # in the meeting
            self.assertIn("do-not-disturb", modes["active"])
            state = google.watch_tick(state, NOW.replace(hour=10, minute=30))  # meeting over
            self.assertEqual(modes["active"], "default")

            box = {"unread": 1, "recent": [{"id": "m1", "from": "Asha", "subject": "Invoice", "link": "L"}]}
            state["mail_checked"] = 0
            state = google.watch_tick(state, NOW.replace(hour=11), mail=lambda: box)   # first run: silent
            box = {"unread": 2, "recent": [{"id": "m2", "from": "Ben", "subject": "Hi", "link": "L2"},
                                           box["recent"][0]]}
            state["mail_checked"] = 0
            sent.clear()
            google.watch_tick(state, NOW.replace(hour=11, minute=5), mail=lambda: box)
            self.assertEqual([(s[0], s[1], s[2]) for s in sent], [("Gmail", "Ben", "Hi")])

    def test_dnd_never_removes_a_mode_it_did_not_set(self):
        calls = []

        def fake_run(argv, **_kw):
            calls.append(argv)
            return mock.Mock(stdout="default do-not-disturb", returncode=0)
        with mock.patch.object(google.subprocess, "run", fake_run):
            google.set_meeting_dnd(True)     # already on (user's own): leave it
            google.set_meeting_dnd(False)
        self.assertFalse(any("-r" in c or "-a" in c for c in calls))


if __name__ == "__main__":
    unittest.main()
