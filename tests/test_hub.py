"""Command Hub search and user-state tests with an isolated XDG tree."""
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "waybar/hub-popup"))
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
