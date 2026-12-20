"""Input summaries keep event, batch and PTY samples separate."""

import csv
import tempfile
import unittest
from pathlib import Path

from input_report import event_tail, read_samples, summary
from input_stages import parse_batch, record_event


class InputReportTests(unittest.TestCase):
    def test_overlapping_input_phases_are_clipped_at_each_write(self):
        raw = dict(frame="12", events="4", previous_end_ns="300000", received_ns="400000",
                   updated_ns="800000", event_starts_ns="400000 510000 650000 775000",
                   event_updates_ns="500000 600000 700000 800000")
        batch = parse_batch(dict(raw))
        samples = {"pin_stream": [900000] * 4, "pin_stream_update": [800000, 550000, 300000, 40000]}
        for i, sent in enumerate((0, 250000, 500000, 760000)):
            record_event(samples, "pin_stream", batch, i, sent)
        def phase(key):
            return [value // 1000 for value in samples["pin_stream_event_" + key]]
        self.assertEqual(phase("busy"), [300, 50, 0, 0])
        self.assertEqual(phase("earlier"), [0, 200, 100, 0])
        self.assertEqual(phase("pickup"), [100, 10, 50, 15])
        self.assertEqual(phase("handle"), [100, 90, 50, 25])
        self.assertEqual(phase("update"), [500, 350, 200, 40])
        self.assertIn("pin_stream event 1 reached p99 at 500.0", summary(samples))
        samples["pin_stream_event_busy"][0] += 1
        with self.assertRaisesRegex(ValueError, "Inconsistent"):
            event_tail(samples, "pin_stream")
        del samples["pin_stream_event_pickup"]
        with self.assertRaisesRegex(ValueError, "Missing"):
            event_tail(samples, "pin_stream")
        for invalid in ("500000", "400000 490000 620000 780000", "400000 520000 600000 810000"):
            with self.assertRaisesRegex(RuntimeError, "handler starts"):
                parse_batch(dict(raw, event_starts_ns=invalid))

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
