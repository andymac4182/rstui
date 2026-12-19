"""Check that the frame gate rejects slow or absent full-screen samples."""

import csv
from pathlib import Path
import tempfile
import unittest

import run


class ProfileTests(unittest.TestCase):
    def test_combined_check_adds_a_separate_timing_pass(self):
        sizes = [(False, False, False), (True, False, False), (False, True, False)]
        timing = [(False, True, True)]
        self.assertEqual(run.profile_order(check=True), sizes)
        self.assertEqual(run.profile_order(timed=True), timing)
        self.assertEqual(run.profile_order(check=True, timed=True), sizes + timing)

    def test_one_size_and_uncached_sources_remain_independent(self):
        for cold, wide in [(True, False), (True, True), (False, True)]:
            self.assertEqual(run.profile_order(cold=cold, wide=wide, check=True),
                             [(cold, wide, False)])
        self.assertEqual(run.profile_order(),
                         [(False, False, False)])

    def test_reject_invalid_timing_rounds_before_copying_sources(self):
        from contextlib import redirect_stderr
        from io import StringIO
        from unittest.mock import patch
        for flags in [["--rounds", "2"], ["--check-frames", "--rounds", "0"],
                      ["--check-frames", "--rounds", "101"]]:
            with self.subTest(flags=flags), redirect_stderr(StringIO()) as stderr:
                with patch("sys.argv", ["run.py", *flags]), self.assertRaises(SystemExit):
                    run.main()
                self.assertIn("--rounds needs", stderr.getvalue())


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
