"""Dmon adapts to the hardware: no NVIDIA GPU or no battery -> those bar modules disappear."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]


class PopupLauncher(unittest.TestCase):
    def test_gpu_popup_is_not_opened_without_nvidia(self):
        script = (ROOT / "waybar/scripts/popup.sh").read_text()
        self.assertIn("No NVIDIA GPU", script)
        self.assertIn("sway/popups-serve.sh", (ROOT / "sway/config").read_text())
        serve = (ROOT / "sway/popups-serve.sh").read_text()
        self.assertIn("""[ "$p" = gpu ] && ! grep -qs '^0x10de$' /sys/bus/pci/devices/*/vendor && continue""", serve)

    def test_popup_script_syntax(self):
        subprocess.run(["sh", "-n", str(ROOT / "waybar/scripts/popup.sh")], check=True)


if __name__ == "__main__":
    unittest.main()
