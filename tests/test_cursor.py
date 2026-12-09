"""Unit tests for theme-driven Dmon cursor colours."""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "core/lib"))
import dmon_cursor  # noqa: E402


class CursorPaletteTests(unittest.TestCase):
    def test_frost_light_mode_uses_black_body_and_white_border(self):
        frost = json.loads((REPO / "branding/themes/frost.json").read_text())
        pal = dmon_cursor.Palette(frost["colors"], frost["mode"])
        self.assertEqual(pal.line, "#FFFFFF")
        self.assertEqual(pal.rim, "#FFFFFF")
        # Body and gradient stops remain dark/black rather than Frost's green accent.
        for hex_col in (pal.hi, pal.body, pal.lo):
            r, g, b, _ = dmon_cursor._rgb(hex_col)
            self.assertLess(max(r, g, b), 0.25)

    def test_dark_theme_keeps_accent_body_and_bg0_outline(self):
        void = json.loads((REPO / "branding/themes/void.json").read_text())
        pal = dmon_cursor.Palette(void["colors"], void["mode"])
        self.assertEqual(pal.body, void["colors"]["accent"])
        self.assertEqual(pal.line, void["colors"]["bg0"])
        self.assertEqual(pal.rim, void["colors"]["fg"])

    def test_build_writes_xcursor_files_for_frost(self):
        frost = json.loads((REPO / "branding/themes/frost.json").read_text())
        with tempfile.TemporaryDirectory() as tmp:
            dest = dmon_cursor.build(frost["colors"], frost["mode"], Path(tmp) / "Dmon")
            default = dest / "cursors" / "default"
            self.assertTrue(default.is_file())
            self.assertTrue(default.read_bytes().startswith(b"Xcur"))
            self.assertTrue((dest / "cursors" / "left_ptr").is_symlink())


if __name__ == "__main__":
    unittest.main()
