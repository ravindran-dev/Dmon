"""Unit tests for the notifications popup quick-action buttons."""
from __future__ import annotations

import importlib.util
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

REPO = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location(
    "notifications_popup",
    REPO / "waybar/notifications-popup/notifications_popup.py",
)
NP = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(NP)


class QuickActionLaunchTests(unittest.TestCase):
    def test_launch_detaching_unlinks_pid_and_spawns_before_on_closed(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            pid_path = os.path.join(tmpdir, "notifications-popup.pid")
            Path(pid_path).write_text("12345")
            events = []

            def fake_close():
                events.append("close_window")

            def fake_flush():
                events.append("flush_events")
                self.assertFalse(os.path.exists(pid_path))

            def fake_popen(cmd, **kwargs):
                events.append(("popen", list(cmd), kwargs.get("start_new_session")))
                self.assertFalse(os.path.exists(pid_path))

            def fake_on_closed():
                events.append("on_closed")
                raise SystemExit(0)

            with patch.object(NP.subprocess, "Popen", side_effect=fake_popen):
                with self.assertRaises(SystemExit):
                    NP._launch_detaching(
                        pid_path,
                        ["/tmp/popup.sh", "wifi"],
                        close_window=fake_close,
                        flush_events=fake_flush,
                        on_closed=fake_on_closed,
                    )

            self.assertEqual(
                events,
                [
                    "close_window",
                    "flush_events",
                    ("popen", ["/tmp/popup.sh", "wifi"], True),
                    "on_closed",
                ],
            )

    def test_dmon_binary_resolves_local_bin_fallback(self):
        self.assertTrue(NP.DMON.endswith("/dmon"))

    def test_quick_buttons_reference_dmon_and_expected_popups(self):
        source = (REPO / "waybar/notifications-popup/notifications_popup.py").read_text()
        self.assertIn("_launch_tool([DMON, \"lock\"])", source)
        self.assertIn("_launch_popup(\"wifi\")", source)
        self.assertIn("_launch_popup(\"bluetooth\")", source)
        self.assertIn("_launch_popup(\"power\")", source)


if __name__ == "__main__":
    unittest.main()
