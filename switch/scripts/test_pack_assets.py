"""Regression tests for reusing SD asset banks across builds."""
import tempfile
import unittest
from pathlib import Path

from pack_assets import check_index, text_fingerprint, write_banks, write_manifest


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
            # A newer program with the same slot list may refresh text/ (--update).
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

    def test_text_fingerprint_tracks_content_not_line_endings(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "a.json").write_bytes(b'{"t":1200}\n')
            (root / "b.otf").write_bytes(b"font")
            files = ["a.json", "b.otf"]
            first = text_fingerprint(root, files)
            self.assertEqual(len(first), 16)
            (root / "a.json").write_bytes(b'{"t":1200}\r\n')
            self.assertEqual(text_fingerprint(root, files), first)
            (root / "a.json").write_bytes(b'{"t":1300}\n')
            self.assertNotEqual(text_fingerprint(root, files), first)
            listing = root / "assets.txt"
            listing.write_text("b.otf\n")
            out = root / "data"
            write_banks([root / "b.otf"], out)
            write_manifest(out, listing, files, "abc1234", "pack", root)
            self.assertIn(f"text={text_fingerprint(root, files)}", (out / "ASSETS_VERSION").read_text())


if __name__ == "__main__":
    unittest.main()
