import importlib.util
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "switch_patch_check", ROOT / "switch/scripts/check-patches.py"
)
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)


class SwitchPatchTests(unittest.TestCase):
    def test_repository_hunks_match(self):
        paths = [*sorted((ROOT / "switch/patches").glob("*.patch")), ROOT / "switch/std/std.patch"]
        for path in paths:
            with self.subTest(path=path):
                self.assertEqual(CHECK.check(path), [])

    def test_truncated_new_file_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "stale.patch"
            path.write_text(
                "--- /dev/null\n+++ b/source.rs\n@@ -0,0 +1,2 @@\n"
                "+fn main() {\n+    return;\n+}\n",
                encoding="utf-8",
            )
            self.assertEqual(len(CHECK.check(path)), 1)


if __name__ == "__main__":
    unittest.main()
