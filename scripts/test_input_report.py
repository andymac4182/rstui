"""Input summaries keep event, batch and PTY samples separate."""

import csv
import os
import tempfile
import unittest
from pathlib import Path

from input_report import csv_rows, event_tail, read_samples, report_totals, summary, write_report
from input_stages import parse_batch, record_event


class InputReportTests(unittest.TestCase):
    def test_totals_do_not_double_count_the_last_move_in_a_batch(self):
        raw = {
            "pin_stream": [100, 300], "pin_stream_update": [90, 280],
            "pin_stream_event_update": [50, 1_100_000],
            "pin_stream_latest": [300], "pin_stream_latest_update": [1_100_000],
            "pin_stream_drop": [100], "pin_stream_drop_update": [30],
            "pin_stream_submit": [95, 295],
        }
        lines = report_totals(list(csv_rows(Path("motion.csv"), raw)))
        self.assertIn("3 input reports", lines)
        self.assertIn("1 took over 1 ms", lines)
        self.assertIn("1,100.0 µs for pin_stream (thread, motion.csv, 2 reports)", lines)
        self.assertNotIn("latest", lines)

    def test_totals_tolerate_an_older_trace_with_only_batch_times(self):
        rows = list(csv_rows(Path("batch.csv"), {"drag": [100], "drag_update": [90]}))
        self.assertIn("No per-event", report_totals(rows))

    def test_worker_submission_and_matching_frame_are_distinct(self):
        row = {"pin_after_drop": [2_100_000], "pin_after_drop_update": [10_000]}
        self.assertNotIn("Output thread", summary(row))
        row["pin_after_drop_submit"] = [20_000]
        report = summary(row)
        self.assertIn("Submit ends at handoff", report)
        self.assertIn("2100.0", report)

    def test_prior_phases_explain_only_the_overlap_with_this_report(self):
        raw = dict(frame="12", events="3", previous_end_ns="300000", received_ns="400000",
                   updated_ns="700000", event_starts_ns="400000 510000 650000",
                   event_updates_ns="500000 600000 700000", prior_cause="messages",
                   prior_start_ns="100000", prior_ready_ns="130000", prior_view_start_ns="140000",
                   prior_view_end_ns="200000", prior_finished_ns="295000")
        batch = parse_batch(dict(raw))
        samples = {}
        for i, sent in enumerate((75000, 175000, 325000)):
            record_event(samples, "pin", batch, i, sent)

        def prior(phase):
            return [v // 1000 for v in samples[f"pin_event_prior_{phase}"]]

        self.assertEqual(prior("older"), [25, 0, 0])
        self.assertEqual(prior("logic"), [30, 0, 0])
        self.assertEqual(prior("setup"), [10, 0, 0])
        self.assertEqual(prior("view"), [60, 25, 0])
        self.assertEqual(prior("output"), [95, 95, 0])
        self.assertEqual(prior("observer"), [5, 5, 0])
        self.assertEqual(prior("messages"), [200, 125, 0])
        self.assertEqual(prior("input"), [0, 0, 0])
        self.assertIn("output 95.0", event_tail(samples, "pin")[1])
        for key in ("pin_event_prior_view", "pin_event_prior_messages"):
            samples[key][1] += 1
            with self.assertRaisesRegex(ValueError, "Inconsistent prior"):
                event_tail(samples, "pin")
            samples[key][1] -= 1
        del samples["pin_event_prior_older"]
        with self.assertRaisesRegex(ValueError, "Incomplete prior"):
            event_tail(samples, "pin")
        for invalid in ({"prior_cause": "none"}, {"prior_view_end_ns": "305000"},
                        {"prior_cause": "?"}, {"prior_start_ns": "-2"}):
            with self.assertRaisesRegex(RuntimeError, "preceding frame"):
                parse_batch(raw | invalid)

    def test_first_frame_has_no_prior_phase_times(self):
        raw = dict(frame="0", events="1", received_ns="300", updated_ns="350",
                   event_starts_ns="300", event_updates_ns="350", previous_end_ns="200",
                   prior_cause="none", prior_start_ns="0", prior_ready_ns="0",
                   prior_view_start_ns="0", prior_view_end_ns="0", prior_finished_ns="0")
        samples = {}
        record_event(samples, "key", parse_batch(raw), 0, 150)
        self.assertEqual(samples["key_event_prior_older"], [50])
        self.assertIn("unobserved", event_tail(samples, "key")[1])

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

    def test_compact_csv_tracks_p99_event_phases_and_separate_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "async-motion.csv"
            out = Path(tmp) / "latency.csv"
            times = [1_000_001, 990_000] + [25_000] * 98
            fields = {
                "move_event_update": times, "move_event_busy": [100] * 100,
                "move_event_earlier": [200] * 100, "move_event_pickup": [300] * 100,
                "move_event_handle": [v - 600 for v in times],
                "move_update": times, "move_submit": [1_500_000] * 100,
                "move": [2_100_000] * 100,
            }
            with path.open("w", newline="") as f:
                writer = csv.writer(f)
                writer.writerow(["workload", "sample", "latency_ns"])
                for name, values in fields.items():
                    writer.writerows((name, n, ns) for n, ns in enumerate(values, 1))
            with self.assertRaisesRegex(ValueError, "destination"):
                write_report([path], path)
            alias = Path(tmp) / "linked.csv"
            os.link(path, alias)
            with self.assertRaisesRegex(ValueError, "destination"):
                write_report([path], alias)
            self.assertEqual(write_report([path], out), 1)
            with out.open(newline="") as f:
                row, = csv.DictReader(f)
            self.assertEqual((row["trace"], row["output"], row["action"]), (path.name, "thread", "move"))
            self.assertEqual(float(row["event_p99_us"]), 990)
            self.assertEqual(float(row["at_p99_handle_us"]), 989.4)
            self.assertEqual(float(row["event_p95_us"]), 25)
            self.assertEqual(int(row["event_over_1ms"]), 1)
            self.assertEqual(float(row["event_max_us"]), 1000.001)
            self.assertEqual(float(row["pty_p99_us"]), 2100)
            self.assertEqual(int(row["pty_over_1ms"]), 100)
            previous = out.read_bytes()
            with path.open("a", newline="") as f:
                csv.writer(f).writerow(["move_event_pickup", 101, 0])
            with self.assertRaisesRegex(ValueError, "Missing event phases"):
                write_report([path], out)
            self.assertEqual(out.read_bytes(), previous)

    def test_csv_marks_unavailable_phases_and_legacy_events_as_missing(self):
        samples = {
            "pin_stream": [60, 100], "pin_stream_update": [40, 20], "pin_stream_flush": [50, 80],
            "pin_stream_latest": [60], "pin_stream_latest_update": [20],
        }
        motion, latest = csv_rows(Path("motion.csv"), samples)
        self.assertEqual(motion["output"], "direct")
        self.assertIsNone(motion["event_samples"])
        self.assertEqual(motion["pty_samples"], 2)
        self.assertEqual(latest["event_samples"], 1)
        self.assertIsNone(latest["at_p99_pickup_us"])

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
