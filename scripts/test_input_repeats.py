"""Input repeats aggregate raw reports and keep the least responsive individual run."""

import csv
import os
import tempfile
import unittest
from pathlib import Path

from input_repeats import combine, compare
from input_report import report_totals


class InputRepeatTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.directories = [Path(tmp.name) / n for n in ("one", "two")]
        self.out = Path(tmp.name) / "comparison.csv"
        self.paths = [d / "motion.csv" for d in self.directories]
        for d in self.directories:
            d.mkdir()

    def trace(self, run, *, positions=2, visible=1, mode="submit", key="pin", events=True):
        action = key + "_stream"
        values = {
            action: [2_000_000] * positions,
            action + "_update": [60_000] * positions,
            action + "_" + mode: [70_000] * positions,
            action + "_latest": [2_000_000] * visible,
            action + "_latest_update": [55_000] * visible,
            action + "_drop": [200_000],
            action + "_drop_update": [80_000],
        }
        if events:
            values[action + "_event_update"] = [50_000] * positions
        with self.paths[run].open("w", newline="") as f:
            writer = csv.writer(f)
            writer.writerow(("workload", "sample", "latency_ns"))
            for name, ns in values.items():
                writer.writerows((name, i, t) for i, t in enumerate(ns, 1))

    def test_pooled_percentile_cannot_hide_a_single_run_miss(self):
        result = combine([[100] * 100, [100] * 98 + [2_000_000, 3_000_000]], "event")
        self.assertEqual(result["event_p99_us"], 0.1)
        self.assertEqual(result["event_p999_us"], 3000)
        self.assertEqual(result["event_worst_p99_us"], 2000)
        self.assertEqual(result["event_worst_run"], 2)
        self.assertEqual(result["event_runs_over_1ms_p99"], 1)
        self.assertEqual(result["event_over_1ms"], 2)
        at_limit = combine([[1_000_000] * 999, [2_000_000]], "pty")
        self.assertEqual(at_limit["pty_p999_us"], 1000)
        self.assertEqual(at_limit["pty_runs_over_1ms_p99"], 1)

    def test_comparison_keeps_all_superseded_moves_and_one_release_per_run(self):
        self.trace(0)
        self.trace(1, visible=2)
        rows = compare(self.directories, self.out)
        move, visible, release = rows
        self.assertEqual(move["event_samples"], 4)
        self.assertEqual(move["event_p99_us"], 50)
        self.assertEqual(move["batch_p99_us"], 60)
        self.assertEqual(move["pty_p99_us"], 2000)
        self.assertEqual(move["pty_runs_over_1ms_p99"], 2)
        self.assertEqual(visible["event_samples"], 3)
        self.assertEqual(release["event_samples"], 2)
        self.assertIn("6 input reports", report_totals(rows))
        with self.out.open() as f:
            self.assertEqual([row["runs"] for row in csv.DictReader(f)], ["2"] * 3)

    def test_missing_traces_or_different_workloads_leave_previous_result_intact(self):
        self.trace(0)
        self.out.write_text("keep")
        with self.assertRaisesRegex(ValueError, "Different trace sets"):
            compare(self.directories, self.out)
        for options, message in [({"positions": 3}, "sample counts"), ({"mode": "flush"}, "writers"),
                                 ({"events": False}, "per-event"), ({"key": "board"}, "actions")]:
            self.trace(1, **options)
            with self.assertRaisesRegex(ValueError, message):
                compare(self.directories, self.out)
        self.assertEqual(self.out.read_text(), "keep")

    def test_explicit_subset_validates_each_requested_trace(self):
        self.trace(0)
        self.trace(1)
        (self.directories[0] / "extra.csv").write_text("other")
        self.assertEqual(len(compare(self.directories, self.out, ["motion.csv"])), 3)
        with self.assertRaisesRegex(ValueError, "outside"):
            compare(self.directories, self.directories[0] / "extra.csv", ["motion.csv"])
        with self.assertRaisesRegex(ValueError, "filenames"):
            compare(self.directories, self.out, ["../motion.csv"])
        with self.assertRaises(FileNotFoundError):
            compare(self.directories, self.out, ["extra.csv"])

    def test_no_overwrite_or_double_counting_through_aliases(self):
        self.trace(0)
        with self.assertRaisesRegex(ValueError, "two run"):
            compare(self.directories[:1], self.out)
        os.link(*self.paths)
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            compare(self.directories, self.out)
        os.link(self.paths[0], self.out)
        with self.assertRaisesRegex(ValueError, "Destination"):
            compare(self.directories, self.out)
