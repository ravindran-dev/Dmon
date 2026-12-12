"""Loading toast for file openings, and scripts that sway runs by path."""
import importlib.util
from pathlib import Path
import re
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class OpenWatch(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("open_watch", ROOT / "sway/open-watch.py")
        self.watch = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.watch)

    def test_opening_a_file_builds_a_toast(self):
        with tempfile.TemporaryDirectory() as tmp:
            entry = Path(tmp) / "org.gnome.Evince.desktop"
            entry.write_text("[Desktop Entry]\nType=Application\nName=Document Viewer\n"
                             "Exec=env X=1 evince %U\nIcon=evince\n")
            command = self.watch.toast_command(str(entry), 42, ["file:///tmp/My%20Notes.pdf"], "1,2")
        self.assertEqual(command[2], "My Notes.pdf")
        self.assertIn("Opening in Document Viewer", command)
        self.assertEqual(command[command.index("--match") + 1], "evince,org.gnome.evince")
        self.assertEqual(command[-2:], ["--pid", "42"])

    def test_plain_app_launches_are_ignored(self):
        self.assertIsNone(self.watch.toast_command("/nowhere.desktop", 1, [], ""))


class RunByPath(unittest.TestCase):
    def test_every_script_sway_executes_directly_is_executable(self):
        config = (ROOT / "sway/config").read_text()
        names = re.findall(r"^\s*(?:exec|exec_always|bindsym .* exec)\s+\S*?/sway/([\w.-]+\.(?:sh|py))", config, re.M)
        self.assertIn("power-mode.sh", names)
        for name in names:
            path = ROOT / "sway" / name
            if path.is_file():
                self.assertTrue(path.stat().st_mode & 0o111, f"{name} is not executable")


if __name__ == "__main__":
    unittest.main()
