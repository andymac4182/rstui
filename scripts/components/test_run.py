"""Check that the frame gate rejects slow or absent full-screen samples."""

import csv
from pathlib import Path
import tempfile
import unittest

import run


class TimingTests(unittest.TestCase):
    def check(self, *samples):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "fixture.csv"
            with path.open("w", newline="") as stream:
                writer = csv.DictWriter(stream, run.FIELDS)
                writer.writeheader()
                for count, total, tail in samples:
                    writer.writerow(dict(fixture="draw", component="Card",
                                         samples_400x120=count,
                                         total_ns_400x120=total,
                                         p99_ns_400x120=tail))
            run.check_frame_times(path)

    def test_budget_boundaries(self):
        self.check((0, 0, 0), (100, 99_999_999, 1_000_000))
        for row in [(0, 0, 0), (99, 10_000, 500), (100, 100_000_000, 1_000_000),
                    (100, 50_000_000, 1_000_001)]:
            with self.subTest(row=row), self.assertRaises(SystemExit):
                self.check(row)

    def test_refuses_to_average_a_slow_fixture_into_faster_ones(self):
        with self.assertRaisesRegex(SystemExit, "draw / Card"):
            self.check((200, 20_000_000, 200_000), (100, 200_000_000, 2_000_000))


if __name__ == "__main__":
    unittest.main()
