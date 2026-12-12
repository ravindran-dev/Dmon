"""waybar-run.sh: early refresh signals don't kill the bar, crashes restart it, reloads replace it.

Uses a fake waybar in a private runtime directory; the real bar is never touched."""
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "sway/waybar-run.sh"


class WaybarRun(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        fakes = {"waybar": f'echo $$ >>"{self.root}/starts"\nexec sleep 60',
                 "swaymsg": f'[ ! -e "{self.root}/sway-gone" ]',
                 "busctl": "exit 0", "notify-send": "exit 0"}
        for name, body in fakes.items():
            (bin_dir / name).write_text(f"#!/bin/sh\n{body}\n")
            (bin_dir / name).chmod(0o755)
        self.env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", XDG_RUNTIME_DIR=str(self.root),
                        XDG_CACHE_HOME=str(self.root / "cache"), WAYLAND_DISPLAY="dmon-test",
                        SWAYSOCK=str(self.root / "sway.sock"))

    def supervise(self):
        proc = subprocess.Popen(["bash", str(SCRIPT)], env=self.env)

        def stop():
            if proc.poll() is None:
                proc.terminate()
            proc.wait(10)
        self.addCleanup(stop)
        return proc

    def bars(self, count):
        path, end = self.root / "starts", time.time() + 10
        while time.time() < end:
            pids = [int(x) for x in path.read_text().split()] if path.exists() else []
            if len(pids) >= count:
                return pids
            time.sleep(0.02)
        self.fail(f"bar was not started {count} time(s)")

    def test_early_refresh_signals_do_not_kill_the_bar(self):
        self.supervise()
        pid = self.bars(1)[0]
        for number in (signal.SIGRTMIN + 9, signal.SIGRTMIN + 11, signal.SIGRTMIN + 17, signal.SIGUSR2):
            os.kill(pid, number)
        time.sleep(0.8)
        self.assertEqual(self.bars(1), [pid])
        os.kill(pid, 0)

    def test_bar_is_restarted_after_a_crash(self):
        self.supervise()
        os.kill(self.bars(1)[0], signal.SIGKILL)
        os.kill(self.bars(2)[1], 0)
        self.assertIn("exited with code 137", (self.root / "cache/dmon/waybar.log").read_text())

    def test_reload_replaces_the_old_bar(self):
        first = self.supervise()
        old = self.bars(1)[0]
        self.supervise()
        new = self.bars(2)[1]
        self.assertEqual(first.wait(10), 0)
        with self.assertRaises(ProcessLookupError):
            os.kill(old, 0)
        os.kill(new, 0)

    def test_logout_ends_the_supervisor(self):
        proc = self.supervise()
        pid = self.bars(1)[0]
        (self.root / "sway-gone").touch()
        os.kill(pid, signal.SIGTERM)
        self.assertEqual(proc.wait(10), 0)
        self.assertEqual(len(self.bars(1)), 1)


if __name__ == "__main__":
    unittest.main()
