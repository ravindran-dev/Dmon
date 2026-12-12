"""Tests for the helpers that are still Python. The dmon command is tested in rust/dmon-cli/tests."""
import runpy
import struct
import tempfile
import unittest
import wave
from pathlib import Path
from unittest.mock import patch

REPO = Path(__file__).resolve().parent.parent


class GpuPanel(unittest.TestCase):

    def test_privileged_helper_toggles_only_valid_nvidia_display_function(self):
        set_policy = runpy.run_path(str(REPO / "nvidia/dmon-gpu-control"))["set_policy"]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            gpu = root / "0000:01:00.0"
            (gpu / "power").mkdir(parents=True)
            control = gpu / "power/control"
            control.write_text("auto")
            (gpu / "vendor").write_text("0x10de")
            (gpu / "class").write_text("0x030000")
            (gpu / "driver").symlink_to(root / "nvidia")
            with patch.dict(set_policy.__globals__, PCI=root, LOCK_DIR=root), patch("subprocess.run") as run:
                run.return_value.returncode = 0
                self.assertEqual(set_policy(gpu.name, "toggle"), "on")
                self.assertEqual(control.read_text(), "on")
                self.assertEqual(set_policy(gpu.name, "toggle"), "auto")
                self.assertEqual(control.read_text(), "auto")
                (gpu / "class").write_text("0x040300")
                with self.assertRaises(ValueError):
                    set_policy(gpu.name, "on")
                with self.assertRaises(ValueError):
                    set_policy("../not-a-pci-device", "on")
            self.assertEqual([call.args[0][1] for call in run.call_args_list], ["is-active", "stop"])


class NotificationSoundTests(unittest.TestCase):
    def test_build_notify_sound_creates_smooth_stereo_wav(self):
        bs = runpy.run_path(str(REPO / "scripts/build-notify-sound.py"))
        with tempfile.TemporaryDirectory() as tmp:
            wav_path = Path(tmp) / "dmon-notify.wav"
            bs["build"](wav_path)
            with wave.open(str(wav_path), "rb") as wf:
                self.assertEqual(wf.getnchannels(), 2)
                self.assertEqual(wf.getsampwidth(), 2)
                self.assertEqual(wf.getframerate(), 48000)
                frames = wf.readframes(wf.getnframes())
            samples = struct.unpack(f"<{len(frames) // 2}h", frames)
            self.assertEqual(samples[0], 0)
            self.assertEqual(samples[-1], 0)
            self.assertLessEqual(max(abs(s) for s in samples), int(0.35 * 32767))


if __name__ == "__main__":
    unittest.main()
