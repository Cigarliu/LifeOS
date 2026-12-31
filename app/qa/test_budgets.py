"""Boundary fixtures for measurement logic. The packaging job tests real UPX output."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from check_budgets import packed_size, sqlite_day


class Budgets(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)

    def image(self, size, original=15_000_000, marker=b"UPX!"):
        data = marker + bytes(size - len(marker))
        (self.root / "LifeOS.exe").write_bytes(data)
        (self.root / "COMMIT").write_text("a" * 40, encoding="ascii")
        meta = dict(commit="a" * 40, packed_bytes=size, original_bytes=original,
                    packed_sha256=hashlib.sha256(data).hexdigest())
        (self.root / "UPX.json").write_text(json.dumps(meta), encoding="utf-8")

    def test_large_original_and_exact_limit(self):
        self.image(10_485_760)
        self.assertEqual(packed_size(self.root), 10_485_760)

    def test_one_byte_over(self):
        self.image(10_485_761)
        with self.assertRaises(ValueError):
            packed_size(self.root)

    def test_missing_marker(self):
        self.image(64, marker=b"none")
        with self.assertRaises(ValueError):
            packed_size(self.root)

    def test_wrong_artifact(self):
        self.image(64)
        (self.root / "LifeOS.exe").write_bytes(b"UPX!" + b"x" * 60)
        with self.assertRaises(ValueError):
            packed_size(self.root)

    def test_mixed_commits(self):
        self.image(64)
        (self.root / "COMMIT").write_text("b" * 40, encoding="ascii")
        with self.assertRaises(ValueError):
            packed_size(self.root)

    def test_no_compression_gain(self):
        self.image(64, original=64)
        with self.assertRaises(ValueError):
            packed_size(self.root)

    def test_sqlite_paired_growth(self):
        self.assertEqual(sqlite_day(100_000_000, 105_000_000), 5_000_000)
        self.assertEqual(sqlite_day(100_000_000, 100_000_000), 0)

    def test_sqlite_one_byte_over(self):
        with self.assertRaises(ValueError):
            sqlite_day(100_000_000, 105_000_001)

    def test_sqlite_invalid_run(self):
        with self.assertRaises(ValueError):
            sqlite_day(10, -1)


if __name__ == "__main__":
    unittest.main()
