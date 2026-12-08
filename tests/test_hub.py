"""Command Hub search and user-state tests with an isolated XDG tree."""
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "waybar/hub-popup"))
import hub_dashboard
from hub_model import Item, Preferences, search


class HubSearch(unittest.TestCase):
    def test_app_subsequence_and_system_action_keywords(self):
        items = [
            Item("firefox.desktop", "Firefox", "Browse the web", ""),
            Item("@restart", "Restart", "Reboot the computer", "", keywords="power"),
            Item("cafe.desktop", "Café", "", ""),
        ]
        self.assertEqual([r.id for r in search(items, "frfx")], ["firefox.desktop"])
        self.assertEqual([r.id for r in search(items, "reboot power")], ["@restart"])
        self.assertEqual([r.id for r in search(items, "cafe")], ["cafe.desktop"])
        self.assertEqual(search(items, "qzxx"), [])


class HubPreferences(unittest.TestCase):
    def test_reorder_persists_and_recents_are_opt_in(self):
        with tempfile.TemporaryDirectory() as root:
            config = Path(root) / "config/hub.json"
            recent = Path(root) / "state/hub-recent.json"
            prefs = Preferences(config, recent, ["kitty.desktop", "thunar.desktop"])
            self.assertTrue(prefs.confirm_power)
            prefs.remember("kitty.desktop")
            self.assertFalse(recent.exists())
            prefs.save(pins=list(reversed(prefs.pins)), show_recent=True)
            prefs.remember("kitty.desktop")
            prefs.remember("thunar.desktop")
            prefs.remember("kitty.desktop")
            restored = Preferences(config, recent, [])
            self.assertEqual(restored.pins, ["thunar.desktop", "kitty.desktop"])
            self.assertEqual(restored.recent, ["kitty.desktop", "thunar.desktop"])


class HubDashboard(unittest.TestCase):
    def test_recent_files_newest_first_and_hidden_skipped(self):
        with tempfile.TemporaryDirectory() as root:
            home = Path(root)
            (home / "Documents/.git").mkdir(parents=True)
            for name, when in (("old.txt", 100), ("new.txt", 200), (".secret", 300), (".git/x", 400)):
                path = home / "Documents" / name
                path.write_text("")
                os.utime(path, (when, when))
            found = hub_dashboard.recent_files(hub_dashboard.user_files(home), 5)
            self.assertEqual([path.name for path, _ in found], ["new.txt", "old.txt"])

    def test_load_figures(self):
        self.assertEqual(hub_dashboard.cpu_times("cpu 10 0 10 70 10 0 0 0 0 0\n"), (20, 100))
        self.assertEqual(hub_dashboard.memory("MemTotal: 8 kB\nMemAvailable: 6 kB\n"), (2048, 8192))
        self.assertEqual(hub_dashboard.age(0, now=7200), "2 h ago")
