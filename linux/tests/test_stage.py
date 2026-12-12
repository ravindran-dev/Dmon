"""The packaged desktop config must stay loadable after author-only parts are removed."""
import importlib.util
import json
from pathlib import Path
import re
import shutil
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class SanitizedDesktop(unittest.TestCase):
    def test_waybar_config_is_still_valid_without_author_modules(self):
        spec = importlib.util.spec_from_file_location("dmon_stage", ROOT / "linux/build/stage.py")
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        with tempfile.TemporaryDirectory() as tmp:
            cfg = Path(tmp)
            for name in ("sway/config", "sway/swayfx.conf", "waybar/config"):
                target = cfg / ("sway/waybar/config" if name == "waybar/config" else name)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / name, target)
            stage.Stager(ROOT, cfg).sanitize_desktop(cfg)
            text = (cfg / "sway/waybar/config").read_text()
        bar = json.loads(re.sub(r"^\s*//.*$", "", text, flags=re.M))
        shown = [m for key, value in bar.items() if key.startswith("modules-") for m in value]
        shown += [m for value in bar.values() if isinstance(value, dict) for m in value.get("modules", [])]
        for module in stage.WAYBAR_DROP_MODULES:
            self.assertNotIn(module, shown)
        self.assertIn("group/system", shown)


if __name__ == "__main__":
    unittest.main()
