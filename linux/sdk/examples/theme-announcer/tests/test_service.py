import os
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))


class ServiceTests(unittest.TestCase):
    @unittest.skipUnless(Path(os.environ.get("DMON_CORE_SOCKET", "/nonexistent")).exists(),
                         "needs the private Dmon Core started by `dmon sdk test`")
    def test_core_reachable(self):
        import dmon_ipc
        with dmon_ipc.Client() as c:
            self.assertEqual(c.call("core.version")["api"].split(".")[0], "1")


if __name__ == "__main__":
    unittest.main()
