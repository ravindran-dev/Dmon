"""Unit tests for the Dmon GPU & Exam Mode popup."""
from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "waybar/scripts"))

SPEC = importlib.util.spec_from_file_location("gpu_popup", REPO / "waybar/gpu-popup/gpu_popup.py")
GP = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GP)


class GpuPopupTests(unittest.TestCase):
    def test_read_gpu_state_when_no_gpu_present(self):
        with patch.object(GP.gpu_mod, "nvidia_gpu", return_value=None):
            st = GP.read_gpu_state()
        self.assertFalse(st["present"])
        self.assertEqual(st["state"], "missing")
        self.assertEqual(st["policy"], "unknown")

    def test_apply_gpu_policy_awakes_and_sleeps_gpu(self):
        with tempfile.TemporaryDirectory() as tmp:
            gpu = Path(tmp) / "0000:01:00.0"
            (gpu / "power").mkdir(parents=True)
            (gpu / "power/runtime_status").write_text("suspended")
            (gpu / "power/control").write_text("auto")

            def fake_set_policy(dev, action):
                (dev / "power/control").write_text(action)
                (dev / "power/runtime_status").write_text("active" if action == "on" else "suspended")

            with patch.object(GP.gpu_mod, "nvidia_gpu", return_value=gpu), \
                 patch.object(GP.gpu_mod, "set_policy", side_effect=fake_set_policy), \
                 patch.object(GP.gpu_mod, "telemetry", return_value="12% 45°C"), \
                 patch.object(GP.gpu_mod, "release_idle_image_runtime") as release:
                awake = GP.apply_gpu_policy("on")
                self.assertEqual((awake["policy"], awake["state"], awake["telemetry"]), ("on", "active", "12% 45°C"))
                release.assert_not_called()

                asleep = GP.apply_gpu_policy("auto")
                self.assertEqual((asleep["policy"], asleep["state"]), ("auto", "suspended"))

    def test_exam_state_and_set_exam_mode(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            flag = tmp_path / "dmon-exam"
            log = tmp_path / "exam-focus.log"
            script = tmp_path / "exam-mode.sh"
            script.write_text("#!/bin/sh\n")
            log.write_text("line1\nline2\n")

            with patch.object(GP, "EXAM_FLAG", str(flag)), \
                 patch.object(GP, "EXAM_LOG", str(log)), \
                 patch.object(GP, "EXAM_SCRIPT", str(script)):
                self.assertFalse(GP.read_exam_state()["active"])

                def fake_run(cmd, **_kw):
                    if cmd[-1] == "on":
                        flag.write_text("autolock=off\n")
                    else:
                        flag.unlink(missing_ok=True)
                    return Mock(returncode=0, stdout="", stderr="")

                with patch.object(GP.subprocess, "run", side_effect=fake_run):
                    on_state = GP.set_exam_mode(True)
                    self.assertTrue(on_state["active"])
                    self.assertIn("line2", on_state["log_tail"])

                    off_state = GP.set_exam_mode(False)
                    self.assertFalse(off_state["active"])

    def test_bar_anchor_resolves_gpu_popup_without_extra_network_probes(self):
        anchor_spec = importlib.util.spec_from_file_location("bar_anchor", REPO / "waybar/scripts/bar_anchor.py")
        anchor = importlib.util.module_from_spec(anchor_spec)
        anchor_spec.loader.exec_module(anchor)

        self.assertEqual(anchor.resolve_button_key("gpu_popup.py"), "gpu")
        with patch.object(anchor, "_text_width", return_value=40), \
             patch.object(anchor, "_probe_battery", return_value="80%"), \
             patch.object(anchor, "_probe_gpu", return_value="sleep"), \
             patch.object(anchor, "_probe_bluetooth") as bt:
            cx = anchor.button_center_x("gpu", 1920, extent={"x": 10, "width": 1900})
            bt.assert_not_called()
        self.assertIsInstance(cx, float)
        self.assertGreater(cx, 1500)

    def test_sleep_still_applies_when_policy_auto_but_gpu_is_active(self):
        self.assertTrue(GP.should_apply_gpu_policy("auto", "active", "auto"))
        self.assertFalse(GP.should_apply_gpu_policy("auto", "suspended", "auto"))
        self.assertTrue(GP.should_apply_gpu_policy("on", "suspended", "on"))
        self.assertFalse(GP.should_apply_gpu_policy("on", "active", "on"))


if __name__ == "__main__":
    unittest.main()
