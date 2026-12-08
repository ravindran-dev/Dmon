"""Unit tests for VolumePopup dynamic mute/volume updates and pactl stream parsing."""
from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

REPO = Path(__file__).resolve().parent.parent
VP_DIR = str(REPO / "waybar/volume-popup")
if VP_DIR not in sys.path:
    sys.path.insert(0, VP_DIR)

AUDIO_SPEC = importlib.util.spec_from_file_location("vp_audio", REPO / "waybar/volume-popup/audio.py")
AUDIO_MOD = importlib.util.module_from_spec(AUDIO_SPEC)
AUDIO_SPEC.loader.exec_module(AUDIO_MOD)


class AudioSubscribeParsing(unittest.TestCase):
    def test_burst_lines_and_partial_chunks_emit_changed(self):
        with patch.object(AUDIO_MOD.Audio, "_start_subscribe_watch", return_value=None):
            aud = AUDIO_MOD.Audio()
        seen = []
        aud.connect("changed", lambda *_: seen.append("changed"))

        # Single OS read containing unrelated client events followed by sink change
        burst = (
            b"Event 'new' on client #1131\n"
            b"Event 'change' on client #1131\n"
            b"Event 'change' on sink #67\n"
            b"Event 'remove' on client #1131\n"
        )
        aud._handle_subscribe_bytes(burst)
        self.assertEqual(len(seen), 1)

        # Split a sink event across two read chunks
        aud._handle_subscribe_bytes(b"Event 'change' on si")
        self.assertEqual(len(seen), 1)
        aud._handle_subscribe_bytes(b"nk #67\n")
        self.assertEqual(len(seen), 2)

        # Unrelated sink-input events must not emit
        aud._handle_subscribe_bytes(b"Event 'change' on sink-input #99\n")
        self.assertEqual(len(seen), 2)


if __name__ == "__main__":
    unittest.main()
