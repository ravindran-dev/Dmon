"""GPU sleep must leave queued or running image work alone."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import Mock, patch


GPU = Path(__file__).resolve().parents[1] / "waybar/scripts/gpu-status.py"


class ImageRelease(unittest.TestCase):
    def test_only_stops_localmind_when_both_queues_are_empty(self):
        release = runpy.run_path(str(GPU))["release_idle_image_runtime"]
        with tempfile.TemporaryDirectory() as temp:
            pid = Path(temp) / "123"
            pid.mkdir()
            (pid / "cmdline").write_bytes(
                b"/home/user/.local/share/localmind/imagegen/.venv/bin/python\0"
                b"main.py\0--listen\x00127.0.0.1\0--port\x008188\0"
            )
            for running, pending, expected in (
                (["render"], [], 0), ([], ["render"], 0), ([], [], 1),
            ):
                with self.subTest(running=running, pending=pending):
                    response = Mock(status=200)
                    response.read.return_value = json.dumps({
                        "queue_running": running, "queue_pending": pending,
                    }).encode()
                    http = Mock()
                    http.getresponse.return_value = response
                    stop = Mock()
                    with patch.dict(release.__globals__, {
                        "PROC": Path(temp), "gpu_client": Mock(return_value=True),
                        "image_pid": Mock(return_value=123),
                    }), patch("http.client.HTTPConnection", return_value=http),                             patch("subprocess.run", stop), patch("builtins.print"):
                        release(Path("/sys/bus/pci/devices/0000:01:00.0"))
                    self.assertEqual(stop.call_count, expected)
                    if expected:
                        self.assertEqual(stop.call_args.args[0],
                                         ["systemctl", "--user", "stop", "localmind-imagegen.service"])
