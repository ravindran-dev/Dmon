import json
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import widget  # noqa: E402


class WidgetTests(unittest.TestCase):
    def test_render_battery(self):
        out = widget.render({"batteries": [{"name": "BAT0", "capacity": 10, "status": "Discharging"}]})
        self.assertEqual(out["class"], "low")

    def test_prints_waybar_json(self):
        out = subprocess.run([sys.executable, "widget.py"], capture_output=True, text=True, check=True,
                             cwd=Path(__file__).resolve().parents[1]).stdout
        self.assertIn("text", json.loads(out.splitlines()[0]))


if __name__ == "__main__":
    unittest.main()
