"""Unit tests for Waybar dynamic active-window Nerd Font icon resolution."""
from __future__ import annotations

import importlib.util
import io
import json
import unittest
from contextlib import redirect_stdout
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("window_title", REPO / "waybar/scripts/window-title.py")
WT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(WT)


class WindowTitleIcons(unittest.TestCase):
    def test_known_apps_map_to_expected_nerd_icons(self):
        self.assertEqual(WT.window_icon("firefox"), "\U000F0239")
        self.assertEqual(WT.window_icon("org.mozilla.firefox"), "\U000F0239")
        self.assertEqual(WT.window_icon("firefox-developer-edition"), "\U000F0239")
        self.assertEqual(WT.window_icon("kitty"), "\U000F018D")
        self.assertEqual(WT.window_icon("Google-chrome"), "\U000F02AF")
        self.assertEqual(WT.window_icon("zen-browser"), "\U000F059F")
        self.assertEqual(WT.window_icon("code-oss"), "\U000F0A1E")
        self.assertEqual(WT.window_icon("nvim"), "\uE6AE")
        self.assertEqual(WT.window_icon("thunar"), "\U000F024B")
        self.assertEqual(WT.window_icon("spotify"), "\U000F04C7")
        self.assertEqual(WT.window_icon("discord"), "\U000F066F")
        self.assertEqual(WT.window_icon("Antigravity"), "\U000F06A9")

    def test_unknown_and_missing_app_id_fallbacks(self):
        self.assertEqual(WT.window_icon("some-custom-app", "Mozilla Firefox"), WT.DEFAULT_ICON)
        self.assertEqual(WT.window_icon("", "Home — Mozilla Firefox"), "\U000F0239")
        self.assertEqual(WT.window_icon("", "Untitled"), WT.DEFAULT_ICON)

    def test_con_app_id_supports_wayland_and_xwayland(self):
        self.assertEqual(WT.con_app_id({"app_id": "firefox"}), "firefox")
        self.assertEqual(
            WT.con_app_id({"app_id": None, "window_properties": {"class": "Google-chrome"}}),
            "Google-chrome",
        )

    def test_event_window_extracts_app_id_and_title(self):
        line = json.dumps({
            "change": "focus",
            "container": {"focused": True, "app_id": "firefox", "name": "Dmon — Mozilla Firefox"},
        })
        self.assertEqual(WT.event_window(line), ("firefox", "Dmon — Mozilla Firefox"))
        unfocused = json.dumps({
            "change": "title",
            "container": {"focused": False, "app_id": "firefox", "name": "bg"},
        })
        self.assertIsNone(WT.event_window(unfocused))

    def test_emit_uses_dynamic_icon_for_active_window(self):
        buf = io.StringIO()
        with redirect_stdout(buf):
            WT.emit(False, "Dmon — Mozilla Firefox", app_id="firefox")
        payload = json.loads(buf.getvalue().strip())
        self.assertIn("\U000F0239 ", payload["text"])
        self.assertEqual(payload["class"], "idle")

    def test_title_icons_inherit_the_live_waybar_foreground(self):
        for busy, title in ((False, ""), (False, "Focused"), (True, "Running")):
            with self.subTest(busy=busy, title=title):
                buf = io.StringIO()
                with redirect_stdout(buf):
                    WT.emit(busy, title, "kitty")
                markup = json.loads(buf.getvalue())["text"]
                self.assertIn("font_family='JetBrainsMono Nerd Font'", markup)
                self.assertNotRegex(markup, r"color=|foreground=|fgalpha=")

    def test_power_saver_animates_active_title_but_clears_a_stale_spinner(self):
        rest, first, interval = WT.spinner_frame("⠹ Removing temporary files", 100, 100, True)
        _, second, _ = WT.spinner_frame("⠹ Removing temporary files", 100, 100.2, True)
        self.assertEqual(rest, "Removing temporary files")
        self.assertNotEqual(first, second)
        self.assertEqual(interval, 1 / WT.SAVER_FPS)
        self.assertEqual(WT.spinner_frame("⠹ Removing temporary files", 100, 108, True),
                         (rest, None, 5.0))


if __name__ == "__main__":
    unittest.main()
