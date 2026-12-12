"""Dmon adapts to the hardware: no NVIDIA GPU or no battery -> those bar modules disappear."""
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "waybar/scripts"))
import bar_anchor  # noqa: E402


def load_gpu_status():
    spec = importlib.util.spec_from_file_location("gpu_status_test", ROOT / "waybar/scripts/gpu-status.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def fake_pci(root, *devices):
    """devices: (name, vendor, class, driver or None)"""
    for name, vendor, klass, driver in devices:
        d = root / "devices" / name
        d.mkdir(parents=True)
        (d / "vendor").write_text(vendor + "\n")
        (d / "class").write_text(klass + "\n")
        if driver:
            target = root / "drivers" / driver
            target.mkdir(parents=True, exist_ok=True)
            (d / "driver").symlink_to(target)
    return root / "devices"


class GpuModule(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.gpu = load_gpu_status()
        self.gpu.RUNTIME = self.root

    def run_main(self, pci):
        self.gpu.PCI = pci
        out = io.StringIO()
        with mock.patch.object(sys, "argv", ["gpu-status.py"]), redirect_stdout(out):
            self.assertEqual(self.gpu.main(), 0)
        return json.loads(out.getvalue())

    def test_intel_only_laptop_hides_the_module(self):
        pci = fake_pci(self.root / "pci", ("0000:00:02.0", "0x8086", "0x030000", "i915"))
        self.assertEqual(self.run_main(pci)["text"], "")
        self.assertEqual((self.root / "graphite-bar-gpu.txt").read_text(), "")

    def test_amd_desktop_hides_the_module(self):
        pci = fake_pci(self.root / "pci", ("0000:03:00.0", "0x1002", "0x030000", "amdgpu"))
        self.assertEqual(self.run_main(pci)["text"], "")

    def test_nvidia_without_driver_explains_instead_of_hiding(self):
        pci = fake_pci(self.root / "pci", ("0000:01:00.0", "0x10de", "0x030200", "nouveau"))
        shown = self.run_main(pci)
        self.assertIn("n/a", shown["text"])
        self.assertIn("driver is not loaded", shown["tooltip"])


class BarLayout(unittest.TestCase):
    def test_hidden_modules_take_no_width(self):
        self.assertEqual(bar_anchor._module_w("", 18.0), 0.0)
        self.assertGreater(bar_anchor._module_w("\U000F08AE 3%", 18.0), 18.0)

    def test_no_gpu_and_no_battery_moves_popups_right(self):
        with mock.patch.object(bar_anchor, "_has_nvidia", lambda: True), \
                mock.patch.object(bar_anchor, "_battery_dir", lambda: "/sys/class/power_supply/BAT0"):
            full = bar_anchor._right_positions(1920, None, "gpu")["gpu"]
        with mock.patch.object(bar_anchor, "_has_nvidia", lambda: False), \
                mock.patch.object(bar_anchor, "_battery_dir", lambda: ""):
            self.assertEqual(bar_anchor._probe_gpu(), "")
            self.assertEqual(bar_anchor._probe_battery(), "")
            bare = bar_anchor._right_positions(1920, None, "gpu")["gpu"]
        self.assertGreater(bare, full)   # nothing to its right any more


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
