"""Arrow-key menu of the installer, including a run on a real pseudo-terminal."""
import os
from pathlib import Path
import pty
import select
import sys
import time
import unittest

INSTALLER = Path(__file__).resolve().parents[1] / "installer"
sys.path.insert(0, str(INSTALLER))
from dmon_installer import menu  # noqa: E402

LABELS = ["Language", "Keyboard", "Disk", "Hostname", "Review and install"]


class MenuKeys(unittest.TestCase):
    def press(self, *keys):
        state = menu.State(LABELS)
        chosen = [state.press(k) for k in keys]
        return state, chosen[-1]

    def test_arrows_wrap_and_enter_selects(self):
        self.assertEqual(self.press("down", "down", "enter")[1], 2)
        self.assertEqual(self.press("up", "enter")[1], 4)

    def test_search_filters_and_escape_clears(self):
        state, chosen = self.press("/", "h", "o", "s", "enter")
        self.assertEqual(chosen, 3)
        state.press("esc")
        self.assertEqual(len(state.visible()), len(LABELS))
        self.assertIsNone(self.press("/", "z", "z", "enter")[1])

    def test_typing_a_number_still_works(self):
        self.assertEqual(self.press("3", "enter")[1], 2)
        self.assertEqual(self.press("9", "enter")[1], 0)

    def test_lines_never_wrap(self):
        state = menu.State(LABELS)
        values = [("x" * 200, "")] * len(LABELS)
        for line in menu.draw_lines(state, values, 3, 60):
            plain = line
            for code in (menu.BAR, menu.DIM, menu.OFF):
                plain = plain.replace(code, "")
            self.assertLessEqual(len(plain), 60)


class RealTerminal(unittest.TestCase):
    def test_arrow_key_bytes_choose_an_item(self):
        script = (f"import sys; sys.path.insert(0, {str(INSTALLER)!r}); from dmon_installer import menu; "
                  "print('PICK', menu.select(['a','b','c'], [('', '')]*3))")
        pid, fd = pty.fork()
        if pid == 0:
            os.environ["TERM"] = "xterm"
            os.execv(sys.executable, [sys.executable, "-c", script])
        seen, sent, deadline = b"", False, time.time() + 10
        while time.time() < deadline and b"PICK " not in seen:
            if select.select([fd], [], [], 0.1)[0]:
                seen += os.read(fd, 4096)
            if not sent and b"Enter select" in seen:
                os.write(fd, b"\x1b[B\x1b[B\r")
                sent = True
        os.waitpid(pid, 0)
        self.assertIn(b"PICK 2", seen)


if __name__ == "__main__":
    unittest.main()
