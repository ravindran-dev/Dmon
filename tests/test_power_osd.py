"""Power-profile popup: one card per profile, shown only on a real change."""
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, ROOT / "sway" / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class PowerOsd(unittest.TestCase):
    def test_every_profile_draws_its_own_card(self):
        osd = load("power_osd_test", "power-osd.py")
        self.assertEqual([osd.PROFILES[p][2] for p in ("performance", "balanced", "power-saver")], [9, 6, 3])
        with tempfile.TemporaryDirectory() as tmp:
            cards = set()
            for profile in osd.PROFILES:
                path = Path(tmp) / f"{profile}.png"
                self.assertEqual(osd.main([profile, "--png", str(path)]), 0)
                cards.add(path.read_bytes())
            self.assertEqual(len(cards), 3)
        self.assertEqual(osd.main(["turbo"]), 2)

    def test_watcher_shows_it_only_when_the_profile_changes(self):
        mode = load("power_mode_test", "power-mode.py")
        with mock.patch.object(mode.subprocess, "Popen") as popen:
            for profile in ("balanced", "balanced", "power-saver", "power-saver", "nonsense", "performance"):
                mode._show_osd(profile)
        self.assertEqual([call.args[0][-1] for call in popen.call_args_list],
                         ["balanced", "power-saver", "performance"])


if __name__ == "__main__":
    unittest.main()
