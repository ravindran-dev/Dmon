"""Tests for the helpers that are still Python. The dmon command is tested in rust/dmon-cli/tests."""
import runpy
import struct
import tempfile
import unittest
import wave
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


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
