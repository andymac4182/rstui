"""Input summaries keep event, batch and PTY samples separate."""

import csv
import tempfile
import unittest
from pathlib import Path

from input_report import read_samples, summary


class InputReportTests(unittest.TestCase):
    def test_burst_uses_each_event_and_pairs_the_nearest_rank_with_its_phases(self):
        obs = list(range(100, 0, -1))
        samples = {
            "board_burst": [n * 10_000 for n in obs],
            "board_burst_event_update": [20_000] * 3200,
            "board_burst_update": [n * 1_000 for n in obs],
            "board_burst_busy": [90_000, 80_000] + [0] * 98,
            "board_burst_pickup": [9_000, 12_000] + [0] * 98,
            "board_burst_handle": [1_000] * 100,
        }
        report = summary(samples)
        self.assertIn("sample 2", report)
        self.assertIn("Prior work 80.0, pickup 12.0, handlers 1.0, other 6.0", report)
        self.assertEqual(report.splitlines()[2].split(),
                         ["board_burst", "3200", "20.0", "20.0", "0", "99.0", "100", "505.0", "990.0", "0"])

    def test_coalesced_stream_keeps_distinct_latest_frames_and_single_release(self):
        report = summary({
            "pin_stream": [700_000, 600_000, 1_100_000],
            "pin_stream_update": [500_000, 400_000, 100_000],
            "pin_stream_event_update": [210_000, 400_000, 100_000],
            "pin_stream_busy": [90_000, 0],
            "pin_stream_latest": [600_000, 1_100_000],
            "pin_stream_latest_update": [400_000, 100_000],
            "pin_stream_drop": [67_000], "pin_stream_drop_update": [24_000],
        })
        self.assertNotIn("Prior work", report)
        self.assertEqual([line.split()[1] for line in report.splitlines()[2:]], ["3", "2", "1"])
        self.assertEqual(report.splitlines()[2].split()[-1], "1")

    def test_late_events_are_visible_even_below_the_p99_threshold(self):
        samples = {
            "move": [1_200_000] * 100,
            "move_update": [1_000_000] * 99 + [1_000_001],
        }
        samples["move_event_update"] = samples["move_update"].copy()
        report = summary(samples).splitlines()[2].split()
        self.assertEqual(report[3:6], ["1000.0", "1", "1000.0"])
        self.assertEqual(report[-1], "100")
        samples["move_event_update"].pop()
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            summary(samples)

    def test_csv_rejects_out_of_order_or_unpaired_values(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "test.csv"
            with path.open("w", newline="") as f:
                writer = csv.writer(f)
                writer.writerows([("workload", "sample", "latency_ns"), ("board", 1, 100),
                                  ("board_update", 1, 10), ("board", 2, 90)])
            with self.assertRaisesRegex(ValueError, "Unpaired"):
                summary(read_samples(path))
            with path.open("a", newline="") as f:
                csv.writer(f).writerow(["board", 2, 90])
            with self.assertRaisesRegex(ValueError, "sequence"):
                read_samples(path)
