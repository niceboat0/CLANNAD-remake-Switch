"""Regression tests for reusing SD asset banks across builds."""
import tempfile
import unittest
from pathlib import Path

from pack_assets import check_index, write_banks, write_manifest


class DataUpdates(unittest.TestCase):
    def test_refuse_old_banks_even_when_slot_count_matches(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            files = [root / "first", root / "second"]
            for file in files:
                file.write_bytes(file.name.encode())
            listing = root / "assets.txt"
            listing.write_text("first\nsecond\n")
            out = root / "data"
            write_banks(files, out)
            write_manifest(out, listing, [], "abc1234", "pack")
            check_index(out, listing, "abc1234")
            with self.assertRaises(SystemExit):
                check_index(out, listing, "def5678")
            listing.write_text("second\nfirst\n")
            with self.assertRaises(SystemExit):
                check_index(out, listing, "abc1234")
            listing.write_text("first\nsecond\n")
            idx = out / "standard.idx"
            data = bytearray(idx.read_bytes())
            data[8:20], data[20:32] = data[20:32], data[8:20]
            idx.write_bytes(data)
            with self.assertRaises(SystemExit):
                check_index(out, listing, "abc1234")


if __name__ == "__main__":
    unittest.main()
