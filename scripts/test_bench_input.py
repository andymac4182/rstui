"""Input timing checks, independent of machine speed."""

import runpy
import tempfile
import sys
import unittest
from pathlib import Path

from devtools_input import verify_counts
from input_stages import InputStages
from pty_session import run_session


DRIVER = runpy.run_path(str(Path(__file__).with_name("bench-input.py")))


class InputTests(unittest.TestCase):
    def test_backpressure_reads_only_the_frame_start_before_new_input(self):
        child = r"""
import os, tty
tty.setraw(0)
os.write(1, b"\033[?2026h\033[1;1Hstart\033[0m\033[?2026l")
assert os.read(0, 1) == b"d"
os.write(1, b"\033[?20")
os.write(1, b"26h")
assert os.read(0, 1) == b"p"
os.write(1, b"\033[1;1Hafter\033[0m\033[?2026l")
assert os.read(0, 1) == b"q"
os.write(1, b"\033[?1049l")
"""

        def drive(screen, wait_for, send, begin_frame):
            wait_for("start")
            send(b"d")
            begin_frame()
            self.assertTrue(screen.line(0).startswith("start"))
            pressed = send(b"p")
            self.assertGreaterEqual(wait_for("after"), pressed)
            send(b"q")

        frames = run_session(Path(sys.executable), ["-c", child], drive, with_frame_start=True)
        self.assertEqual(frames, 2)

    def test_replay_modes_require_matching_options(self):
        import contextlib
        import io
        import os
        from unittest.mock import patch

        for arguments, message in (
            (["--cpu"], "needs macOS and --drag-hz"),
            (["--cpu-intervals"], "requires --csv"),
            (["--cpu-intervals", "--csv", "run.csv"], "needs macOS and --drag-hz"),
            (["--coalesce-output"], "requires --output-thread"),
            (["--hold-drop"], "needs --hold-moves"),
            (["--hold-regrab"], "needs --hold-drop"),
            (["--hold-key"], "needs --hold-regrab"),
            (["--hold-output-ms", "11", "--hold-moves", "8", "--hold-drop", "--hold-regrab", "--hold-key"],
             "four ms beyond"),
            (["--hold-output-ms", "18", "--hold-moves", "8", "--hold-drop", "--hold-regrab", "--hold-key",
              "--inbox", "--count", "585"], "between 100 and 584"),
            (["--hold-output-ms", "10", "--hold-moves", "8", "--hold-drop", "--hold-regrab"],
             "three ms beyond"),
            (["--hold-output-ms", "12", "--hold-moves", "8", "--hold-drop", "--hold-regrab", "--inbox",
              "--count", "647"], "between 100 and 646"),
            (["--hold-live"], "requires --hold-output-ms"),
            (["--hold-output-ms", "4", "--hold-live", "--count", "1536"], "between 100 and 1535"),
            (["--hold-output-ms", "4", "--inbox", "--count", "1536"], "between 100 and 1535"),
            (["--hold-output-ms", "8", "--hold-moves", "8", "--hold-drop"], "at least one more ms"),
        ):
            with self.subTest(arguments=arguments), patch.object(sys, "argv", ["bench-input", *arguments]):
                errors = io.StringIO()
                with patch.dict(os.environ), contextlib.redirect_stderr(errors), self.assertRaises(SystemExit) as exc:
                    DRIVER["main"]()
                self.assertEqual(exc.exception.code, 2)
                self.assertIn(message, errors.getvalue())

    def test_process_counters_stop_at_the_read_with_the_verified_drop(self):
        from mac_cpu import StreamCounters
        readings = iter([(100, 200), (170, 260), (200, 250), (800, 700)])
        cpu = StreamCounters(lambda pid: next(readings))
        cpu.start(32, 100)
        for stamp in (512, 543, 543, 890):
            cpu.record(32, stamp, stamp + 1)
        with self.assertRaisesRegex(RuntimeError, "matching release"):
            cpu.commit(600, 10, 7, 1000, 994.5)
        cpu.commit(543, 10, 7, 1000, 994.5)
        self.assertEqual(cpu.result, {
            "requested_hz": 1000, "effective_hz": 994.5,
            "reports_including_release": 10, "painted_positions": 7,
            "instructions": 100, "cycles": 50, "terminal_bytes": 444,
            "instructions_per_report": 10, "cycles_per_report": 5,
        })
        with self.assertRaisesRegex(RuntimeError, "painted motion"):
            cpu.commit(543, 10, 10, 1000, 994.5)

    def test_cpu_intervals_cover_every_write_through_the_matching_release(self):
        from mac_cpu import StreamCounters, Usage

        data = iter([
            Usage(10, 20, 10, 2, 0, 1, 3),
            Usage(10, 20, 10, 2, 0, 16, 20),  # descheduled for a full interval
            Usage(35, 55, 25, 6, 1, 40, 42),
            Usage(40, 63, 28, 7, 1, 62, 64),
            Usage(95, 95, 88, 9, 2, 75, 78),  # after the matching read
        ])
        cpu = StreamCounters(lambda pid: next(data), sample_intervals=True)
        cpu.start(9, 15)
        cpu.before_write(9)
        cpu.before_write(9)
        cpu.record(9, 60, 20)
        cpu.record(9, 60, 20)
        cpu.record(9, 72, 35)
        with self.assertRaisesRegex(RuntimeError, "Missing write times"):
            cpu.commit(60, 3, 1, 1000, 1000)
        cpu.commit(60, 3, 1, 1000, 1000, writes=[6, 25, 44], updates=[26, 9, 4])
        totals = cpu.result
        windows = totals["intervals"]
        self.assertEqual([r["gap_ns"] for r in windows], [19, 19, 16])
        self.assertEqual([r["update_ns"] for r in windows], [26, 9, 4])
        self.assertEqual(windows[0]["cycles"], 0)
        self.assertEqual(windows[1], {
            "report": 2, "write_offset_ns": 19, "update_ns": 9, "gap_ns": 19,
            "sample_from_ns": -7, "sample_to_ns": 16, "start_read_ns": 4, "end_read_ns": 2,
            "instructions": 25, "cycles": 35, "user_ns": 15, "system_ns": 4, "pageins": 1,
        })
        for key in ("instructions", "cycles"):
            self.assertEqual(sum(r[key] for r in windows), totals[key])
        self.assertEqual(windows[-1]["sample_to_ns"], 19)

    def test_cpu_intervals_reject_missing_or_misaligned_samples(self):
        from mac_cpu import intervals, Usage

        first = Usage(10, 20, 1, 2, 0, 1, 3)
        last = Usage(15, 22, 3, 3, 1, 10, 12)
        with self.assertRaisesRegex(RuntimeError, "Missing input times"):
            intervals([first, last], [5], 8, [])
        with self.assertRaisesRegex(RuntimeError, "out of order"):
            intervals([first, last], [2], 8, [1])
        with self.assertRaisesRegex(RuntimeError, "precedes release"):
            intervals([first, last], [5], 11, [1])
        with self.assertRaisesRegex(RuntimeError, "moved backwards"):
            intervals([first, last._replace(cycles=19)], [5], 8, [1])

    def test_cpu_times_use_the_host_timebase(self):
        from unittest.mock import patch
        from mac_cpu import usage, Usage

        info = [0] * 37
        info[2], info[3], info[6], info[31], info[32] = 6, 9, 2, 1234, 5678
        with patch("mac_cpu._timebase", return_value=(125, 3)), \
                patch("mac_cpu._usage", return_value=info), \
                patch("mac_cpu.time.clock_gettime_ns", side_effect=[10, 17]):
            self.assertEqual(usage(99), Usage(1234, 5678, 250, 375, 2, 10, 17))

    def test_child_counters_must_advance(self):
        from mac_cpu import StreamCounters
        cpu = StreamCounters(lambda pid: (1, 2))
        cpu.start(42, 0)
        cpu.record(42, 9, 12)
        with self.assertRaisesRegex(RuntimeError, "unavailable"):
            cpu.commit(9, 10, 5, 1000, 994.5)
        cpu.record(42, 12, 0)
        with self.assertRaisesRegex(RuntimeError, "No child output"):
            cpu.commit(12, 10, 5, 1000, 994.5)

    def test_first_frame_stops_at_end_of_first_sync_update(self):
        child = r"""
import os, tty, time
tty.setraw(0)
os.write(1, b"\033[?2026h\033[1;1Hfirst\033[0m\033[?20")
time.sleep(.005)
os.write(1, b"26l")
assert os.read(0, 1) == b"a"
os.write(1, b"\033[?2026h\033[2;1Hsecond\033[0m\033[?2026l")
assert os.read(0, 1) == b"q"
os.write(1, b"\033[?1049l")
"""
        launch = {}
        stamps = []

        def clock():
            import time
            stamps.append(time.monotonic_ns())
            return stamps[-1]

        def drive(screen, wait_for, send):
            first = wait_for("first")
            self.assertEqual(launch["first_frame_ns"], first - stamps[0])
            sent = send(b"a")
            self.assertEqual(launch["first_input_ns"], sent - stamps[0])
            wait_for("second")
            self.assertEqual(launch["first_frame_ns"], first - stamps[0])
            send(b"q")
            self.assertEqual(launch["first_input_ns"], sent - stamps[0])

        frames = run_session(Path(sys.executable), ["-c", child], drive, launch=launch, clock=clock)
        self.assertEqual(frames, 2)
        if "max_rss_bytes" in launch:
            self.assertGreater(launch["max_rss_bytes"], 0)

    def test_first_drag_uses_one_trace_per_launch_and_preserves_event_counts(self):
        from contextlib import redirect_stdout
        from io import StringIO
        from types import SimpleNamespace
        from first_drag import first_drags

        args = SimpleNamespace(count=3, async_runtime=False, check_allocations=True,
                               observe_ms=0, inbox=False)
        launches = []

        def play(stages, launch):
            n = launch["sample"]
            self.assertFalse(stages.path.exists())
            columns = ("frame,received_ns,events,updated_ns,ready_ns,finished_ns,produced,bracket_ns,"
                       "event_updates_ns,allocations,allocated_bytes,deallocations,net_live_bytes,reallocations")
            stages.path.write_text(f"{columns}\n1,20,2,30,31,35,1,1,24 30,0,0,0,0,0\n")
            launch["first_frame_ns"] = 1000 + n
            launch["first_input_ns"] = 2000 + n
            stages.record("board_burst", 10, 40 + n, 2)
            return {"board_burst": [30 + n]}

        with tempfile.TemporaryDirectory() as d, redirect_stdout(StringIO()):
            results = first_drags("board", Path(d), args, play, launches)
        self.assertEqual(results["first_board_burst"], [31, 32, 33])
        self.assertEqual(results["first_board_burst_event_update"], [14, 20] * 3)
        self.assertEqual([r["checked_reports"] for r in launches], [2] * 3)
        self.assertEqual([r["first_frame_ns"] for r in launches], [1001, 1002, 1003])

    def test_independent_gesture_history_counts(self):
        lines = ["│Press    2    1 µs", "│Drag     256     87 ns", "│Release      2      1 µs"]
        verify_counts(lines)
        for bad in [lines[:-1], lines[1:], [lines[0], "│Drag 2560 87 ns", lines[-1]]]:
            with self.assertRaisesRegex(RuntimeError, "reports"):
                verify_counts(bad)

    def test_inbox_counts_distinguish_processing_from_shutdown(self):
        with tempfile.TemporaryDirectory() as d:
            stages = InputStages(Path(d) / "pin.csv", async_runtime=True, inbox=True)
            header = ("received,queued,sent,full,elapsed_ns,allocations,allocated_bytes,"
                      "deallocations,reallocations\n")
            f = stages.path.with_suffix(".inbox.csv")
            f.write_text(header + "500,12,512,1,10000000,0,0,0,0\n")
            stats = stages.deliveries()
            self.assertEqual(stats["rate"], 50_000)
            self.assertEqual(stats["queued"], 12)
            for row in ("0,3,3,0,5", "2,3,20,0,5", "2,3,5,0,0", "2,-1,1,0,1",
                        "2,4097,4099,0,1"):
                f.write_text(header + row + ",0,0,0,0\n")
                with self.assertRaises(RuntimeError):
                    stages.deliveries()

            for heap in ("1,64,0,0", "0,0,1,0", "0,0,0,1"):
                f.write_text(header + "500,12,512,1,10000000," + heap + "\n")
                stages.check_allocations = False
                self.assertEqual(stages.deliveries()["rate"], 50_000)
                stages.check_allocations = True
                with self.assertRaisesRegex(RuntimeError, "live chat session"):
                    stages.deliveries()

    def test_sgr_coordinates_and_release(self):
        pointer = DRIVER["pointer"]
        self.assertEqual(pointer(0, 0, "press"), b"\x1b[<0;1;1M")
        self.assertEqual(pointer(399, 119, "move"), b"\x1b[<32;400;120M")
        self.assertEqual(pointer(25, 12, "drop"), b"\x1b[<0;26;13m")

    def test_rejects_an_earlier_matching_frame(self):
        class Screen:
            def line(self, row):
                return "old"

        with self.assertRaisesRegex(RuntimeError, "stale frame"):
            DRIVER["measure"](Screen(), lambda *args: 21, lambda keys: 22, 0, [(b"x", "new")])
        with self.assertRaisesRegex(RuntimeError, "already saw"):
            DRIVER["measure"](Screen(), None, None, 0, [(b"x", "old")])

    def test_gesture_across_held_frames_uses_each_report_timestamp(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "follow.csv"
            header = ("frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,"
                      "bracket_ns,event_kinds,event_starts_ns,event_updates_ns\n")
            path.write_text(header + "1,1,1,12000,13000,14000,51000,1,press,12000,13000\n"
                            "2,2,1,52000,57000,58000,66000,1,drag drag,52000 56000,54000 57000\n")
            tags = ["press", "drag", "drag"]

            def example(writes, kinds=tags):
                stages = InputStages(path, check_events=True)
                stages.record_gesture("pin_follow", writes, 68000, kinds)
                return stages.totals()

            data = example([9000, 26000, 43000])
            self.assertEqual(data["pin_follow_event_update"], [4000, 28000, 14000])
            self.assertEqual(data["pin_follow_write_gap"], [17000, 17000])
            self.assertEqual(data["pin_follow_update"], [14000])
            self.assertEqual(data["pin_follow_ready"], [15000])
            self.assertEqual(data["pin_follow_flush"], [23000])
            with self.assertRaisesRegex(ValueError, "Invalid gesture"):
                example([9000, 43000, 26000])
            with self.assertRaisesRegex(RuntimeError, "preceded"):
                example([9000, 54000, 62000])
            with self.assertRaisesRegex(RuntimeError, "Expected"):
                example([9000, 26000, 43000], tags[::-1])

    def test_split_burst_tracks_first_report_and_last_update(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batches.csv"
            path.write_text(
                "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns\n"
                "0,1,1,100,200,300,400,10\n"
                "2,12,1,12000,13000,14000,15000,40\n"
                "3,20,1,16000,17000,18000,21000,40\n"
            )
            stages = InputStages(path)
            stages.record("burst", 10000, 20000, 32)
            self.assertEqual(stages.totals(), {
                "burst_decoded": [2000], "burst_update": [7000],
                "burst_ready": [8000], "burst_flush": [11000],
            })
            path.write_text(
                "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns,previous_end_ns,view_ns\n"
                "2,12,1,12000,13000,14000,15000,40,10500,700\n"
                "3,20,1,16000,17000,18000,21000,40,15070,2200\n"
            )
            self.assertEqual(stages.totals(), {
                "burst_decoded": [2000], "burst_update": [7000],
                "burst_ready": [8000], "burst_flush": [11000],
                "burst_busy": [500], "burst_pickup": [1500],
                "burst_handle": [2000], "burst_settle": [2000],
                "burst_draw": [4000], "burst_view": [2900], "burst_backend": [1100],
            })
            for count in (31, 33):
                stages = InputStages(path)
                stages.record("burst", 10000, 20000, count)
                with self.assertRaises(RuntimeError):
                    stages.totals()

    def test_per_event_clock_in_split_bursts(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batches.csv"
            header = "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns,event_updates_ns\n"
            first = "1,2,1,11100,12200,12400,12500,15,11200 12200\n"
            for stamps in ["13100 13300", "13100", "13300 13100", "12000 13300", "bad", "", "13100 13200"]:
                path.write_text(header + first + f"2,2,1,13000,13300,13500,14000,30,{stamps}\n")
                stages = InputStages(path)
                stages.record("burst", 10000, 15000, 4)
                if stamps == "13100 13300":
                    totals = stages.totals()
                    self.assertEqual(totals["burst_update"], [3300])
                    self.assertEqual(totals["burst_event_update"], [1200, 2200, 3100, 3300])
                else:
                    with self.subTest(stamps=stamps), self.assertRaisesRegex(RuntimeError, "handler time"):
                        stages.totals()

    def test_split_input_matches_the_report_kind_and_both_writes(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batches.csv"
            header = "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns,event_kinds,event_updates_ns\n"
            for tag, sent in [("drag", 41000), ("key", 41000), ("drag", 66000)]:
                path.write_text(header + f"1,1,1,52000,55000,57000,61000,100,{tag},55000\n")
                stages = InputStages(path)
                stages.record("move", 10000, 80000, resumed=sent, expected=["drag"])
                if tag == "drag" and sent == 41000:
                    totals = stages.totals()
                    self.assertEqual(totals["move_wire_gap"], [31000])
                    self.assertEqual(totals["move_after_gap"], [14000])
                    self.assertEqual(totals["move_event_update"], [45000])
                else:
                    with self.subTest(tag=tag, sent=sent), self.assertRaises(RuntimeError):
                        stages.totals()

    def test_tick_can_reflow_before_resize_dispatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batches.csv"
            header = "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns,event_kinds,event_updates_ns\n"
            for tags in ["resize-240x80 release", "resize-400x120 release", "drag release",
                         "resize-240x80 resize-240x80", "resize-240x80"]:
                path.write_text(header + f"3,2,1,16000,18000,19000,20000,30,{tags},17000 18000\n")
                stages = InputStages(path)
                stages.record("board_resize_240x80", 10000, 12000)
                if tags == "resize-240x80 release":
                    totals = stages.totals()
                    self.assertEqual(totals["board_resize_240x80_update"], [8000])
                    self.assertEqual(totals["board_resize_240x80_event_update"], [7000])
                    self.assertEqual(totals["board_resize_240x80_reflow_lead"], [5000])
                else:
                    with self.subTest(tags=tags), self.assertRaises(RuntimeError):
                        stages.totals()

    def test_allocation_check_includes_warmup_and_split_bursts(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batches.csv"
            header = "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns"
            row = "2,3,1,12000,13000,14000,15000,40"
            path.write_text(f"{header}\n{row}\n")
            with self.assertRaisesRegex(RuntimeError, "Missing per-event"):
                InputStages(path, check_events=True).batches()
            stages = InputStages(path, check_allocations=True)
            stages.record("move", 10000, 22000, 3)
            with self.assertRaisesRegex(RuntimeError, "Missing allocation counters"):
                stages.totals()
            for delta in ["0,0,0,0,0", "1,0,0,0,0", "0,3,0,0,0", "0,0,1,0,0", "0,0,0,-1,0", "0,0,0,0,1", "early"]:
                early = "1,1,1,0,0" if delta == "early" else "0,0,0,0,0"
                move = "0,0,0,0,0" if delta == "early" else delta
                path.write_text(
                    f"{header},allocations,allocated_bytes,deallocations,net_live_bytes,reallocations\n"
                    f"0,1,1,100,200,300,400,10,{early}\n"
                    f"{row},{move}\n"
                    "4,2,1,16000,17000,18000,21000,40,0,0,0,0,0\n"
                )
                stages = InputStages(path, check_allocations=True)
                stages.record("burst", 10000, 22000, 5)
                if delta == "0,0,0,0,0":
                    stages.totals()
                    self.assertEqual((stages.checked_batches, stages.checked_reports), (3, 6))
                    with self.assertRaisesRegex(RuntimeError, "counted twice"):
                        stages.totals()
                else:
                    frame = 0 if delta == "early" else 2
                    with self.subTest(delta=delta), self.assertRaisesRegex(RuntimeError, f"batches frame {frame}"):
                        stages.totals()

    def test_rejects_clock_skew_skipped_frames_and_stale_updates(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "batches.csv"
            for row in ["1,1,1000,2000,3000,4000,50", "1,0,14000,14000,14000,14000,10",
                        "1,1,12000,11000,13000,14000,50", "1,1,12000,13000,14000,15000,4500",
                        "1,1,12000,20000,26000,27000,10"]:
                path.write_text(
                    "frame,events,produced,received_ns,updated_ns,ready_ns,finished_ns,bracket_ns\n"
                    f"0,{row}\n"
                )
                stages = InputStages(path)
                stages.record("drop", 10000, 20000)
                with self.subTest(row=row), self.assertRaises(RuntimeError):
                    stages.totals()

    def test_drawer_reverses_without_repeating_the_grip_or_release(self):
        from drag_stream import drawer_position, preview
        path = [drawer_position(i) for i in range(280)]
        self.assertEqual(len(set(path)), 280)
        self.assertEqual(path[0], drawer_position(len(path)))
        for i, (x, y) in enumerate(path):
            self.assertNotIn(x, (364, 335, 332))
            self.assertEqual(y, 26)
            self.assertLessEqual(abs(x - path[i - 1][0]), 2)
            self.assertEqual(preview("drawer", i), ("╭", 0, x))

    def test_live_gallery_groups_also_work_in_discrete_runs(self):
        from gallery_input import gallery_cases, GESTURES

        self.assertEqual(gallery_cases(None, True), ())
        self.assertEqual(gallery_cases(None, False), GESTURES)
        for stream in [False, True]:
            self.assertEqual(gallery_cases("board", stream), ())
            self.assertEqual(gallery_cases("divider", stream), ("divider",))
            groups = [gallery_cases(k, stream) for k in ("table", "drawer", "calendar")]
            self.assertEqual(sum(groups, ()), GESTURES)

    def test_a_batch_returning_to_the_same_slot_has_no_new_presentation(self):
        from drag_stream import verify

        def batch(frame, received, *updates):
            return dict(frame=frame, events=len(updates), produced=1, bracket_ns=0,
                        event_updates_ns=updates, received_ns=received, updated_ns=updates[-1],
                        ready_ns=updates[-1] + 10, finished_ns=updates[-1] + 20)

        def slot(value):
            return lambda actual: actual == value

        a, b, dropped = map(slot, ("a", "b", "dropped"))
        # Start on B. A followed by B gets coalesced before the first
        # flush. The next A is the only visible move before release.
        reports = [10000, 11000, 12000, 13000]
        trace = [batch(3, 10010, 10050, 11050), batch(4, 12010, 12100), batch(5, 13040, 13100)]
        frames = [("b", 11100), ("a", 12200), ("dropped", 13400)]
        result = verify("month", trace, reports, iter(frames), b, dropped, [a, b])
        self.assertEqual(result["month_stream_event_update"], [50, 50, 100])
        self.assertEqual(result["month_stream_update"], [1050, 50, 100])
        self.assertEqual(result["month_stream"], [2200, 1200, 200])
        self.assertEqual(result["month_stream_latest"], [200])
        self.assertEqual(result["month_stream_drop"], [400])
        with self.assertRaisesRegex(RuntimeError, "Unexpected month"):
            verify("month", trace, reports, iter([("wrong", 11080), *frames]), b, dropped, [a, b])

    def test_stream_keeps_superseded_reports_and_drop_separate(self):
        from drag_stream import preview, verify
        from pty_screen import Screen, DEFAULT

        def painted(*targets):
            screen = Screen(400, 120)
            for label, y, x in targets:
                screen.rows[y][x:x + len(label)] = [(c, DEFAULT) for c in label]
            return screen

        def batch(frame, events, received, updated):
            return dict(frame=frame, events=events, produced=1, bracket_ns=0,
                        received_ns=received, updated_ns=updated,
                        ready_ns=updated + 100, finished_ns=updated + 2200)

        prior = ("pickup", 10, 20)
        final = ("placed", 2, 6)
        middle = preview("board", 1)
        sent = [10_000, 11_000, 12_000, 13_000]
        batches = [batch(2, 1, 4000, 4500), batch(4, 2, 10400, 11400), batch(5, 2, 12400, 13400)]
        frames = [(painted(prior), 10700), (painted(middle), 11800), (painted(final), 13700)]
        measured = verify("board", batches, sent, iter(frames), prior, final)
        self.assertEqual(measured["board_stream_write_gap"], [1000, 1000, 1000])
        self.assertEqual(measured["board_stream_update"], [1400, 400, 1400])
        stamped = [batches[0], batches[1] | {"event_updates_ns": [10500, 11400]},
                   batches[2] | {"event_updates_ns": [12700, 13400]}]
        timed = verify("board", stamped, sent, iter(frames), prior, final)
        self.assertEqual(timed["board_stream_event_update"], [500, 400, 700])
        self.assertEqual(timed["board_stream_drop_update"], [400])
        self.assertEqual(timed["board_stream_drop_event_update"], [400])
        typed = [stamped[1] | {"event_kinds": ["drag", "drag"]},
                 stamped[2] | {"event_kinds": ["drag", "release"]}]
        self.assertEqual(verify("board", typed, sent, iter(frames), prior, final), timed)
        detailed = [
            typed[0] | {"event_starts_ns": [10400, 11350], "previous_end_ns": 10300, "view_ns": 250},
            typed[1] | {"event_starts_ns": [12400, 13200], "previous_end_ns": 12300, "view_ns": 80},
        ]
        metrics = verify("board", detailed, sent, iter(frames), prior, final)
        self.assertEqual(metrics["board_stream_event_busy"], [300, 0, 300])
        self.assertEqual(metrics["board_stream_event_handle"], [100, 50, 300])
        self.assertEqual(metrics["board_stream_drop_event_busy"], [0])
        self.assertEqual(metrics["board_stream_drop_event_pickup"], [200])
        self.assertEqual(metrics["board_stream_drop_event_handle"], [200])
        typed[-1]["event_kinds"] = ["release", "drag"]
        with self.assertRaisesRegex(RuntimeError, "Unexpected board event"):
            verify("board", typed, sent, iter(frames), prior, final)
        self.assertEqual(measured["board_stream_flush"], [3600, 2600, 3600])
        self.assertEqual(measured["board_stream"], [1800, 800, 1700])
        self.assertEqual(measured["board_stream_latest"], [800])
        self.assertEqual(measured["board_stream_latest_update"], [400])
        self.assertEqual(measured["board_stream_dispatch"], [400])
        self.assertEqual(measured["board_stream_handle"], [1000])
        self.assertEqual(measured["board_stream_settle"], [100])
        self.assertEqual(measured["board_stream_draw"], [2100])
        self.assertNotIn("board_stream_view", measured)
        for previous, busy in ((9800, 0), (10250, 250)):
            timed = [batches[1] | {"previous_end_ns": previous, "view_ns": 1800}, batches[2]]
            values = verify("board", timed, sent, iter(frames), prior, final)
            self.assertEqual(values["board_stream_busy"], [busy])
            self.assertEqual(values["board_stream_pickup"], [400 - busy])
            self.assertEqual(values["board_stream_view"], [1800])
            self.assertEqual(values["board_stream_backend"], [300])
        for previous, view in ((0, 2101), (0, -1), (10500, 100)):
            timed = [batches[1] | {"previous_end_ns": previous, "view_ns": view}, batches[2]]
            with self.assertRaisesRegex(RuntimeError, "Invalid frame phases"):
                verify("board", timed, sent, iter(frames), prior, final)
        self.assertEqual(measured["board_stream_drop_update"], [400])
        self.assertEqual(measured["board_stream_drop"], [700])

        for bad in (frames[:2], frames[2:], [(painted(middle, prior), 11800)],
                    [(painted(preview("board", 0)), 11800), frames[2]]):
            with self.assertRaises(RuntimeError):
                verify("board", batches, sent, iter(bad), prior, final)
        for invalid in (batches[:2], [batch(0, 3, 10800, 11000)], [batch(1, 5, 10400, 15000)],
                        [batch(1, 2, 10400, 11900) | {"produced": 0}]):
            with self.assertRaises(RuntimeError):
                verify("board", invalid, sent, iter(frames), prior, final)

    def test_stream_drains_full_duplex_pty_during_partial_writes(self):
        child = r"""
import os, signal, tty
tty.setraw(0)
signal.alarm(8)
def frame(column):
    os.write(1, f"\033[?2026h\033[3;{column}Hx\033[0m\033[?2026l".encode())
frame(1)
assert os.read(0, 1) == b"a"
payload = b"q" * 262144
view = memoryview(payload)
while view:
    view = view[os.write(1, view):]
frame(2)
seen = bytearray()
while len(seen) < len(payload):
    seen.extend(os.read(0, 4096))
assert seen == payload
frame(3)
assert os.read(0, 1) == b"z"
os.write(1, b"\033[?1049l")
"""
        def drive(screen, wait_for, send, stream):
            before = wait_for("x", 2, column=0)
            sent, frames = stream([b"a" + b"q" * 262144], 1000, "x", 2, 2)
            stamps = [arrival for _, arrival in frames]
            self.assertEqual(len(stamps), 3)
            self.assertEqual(stamps[0], before)
            self.assertLessEqual(sent[0], stamps[1])
            self.assertLessEqual(stamps[1], stamps[2])
            send(b"z")

        self.assertEqual(run_session(Path(sys.executable), ["-c", child], drive, with_stream=True), 3)

    def test_stream_keeps_draining_the_terminal_while_decoding_a_long_drag(self):
        import select
        from unittest.mock import patch
        child = r"""
import os, tty
tty.setraw(0)
def frame(column):
    return f"\033[?2026h\033[3;{column}Hx\033[0m\033[?2026l".encode()
os.write(1, frame(1))
assert os.read(0, 1) == b"a"
os.write(1, b"".join(frame(i + 2) for i in range(64)))
assert os.read(0, 1) == b"z"
os.write(1, b"\033[?1049l")
"""
        def drive(screen, wait_for, send, stream):
            wait_for("x", 2, column=0)
            poll, draw = select.select, screen.draw
            decoded = 0
            checks = []

            def paint(*args):
                nonlocal decoded
                draw(*args)
                decoded += 1

            def check(*args):
                if 0 < decoded < 64:
                    checks.append(decoded)
                return poll(*args)

            with patch.object(screen, "draw", paint), patch.object(select, "select", check):
                sent, frames = stream([b"a"], 1000, "x", 2, 64)
            self.assertTrue(checks)
            arrivals = [stamp for _, stamp in frames]
            self.assertEqual(len(arrivals), 65)
            self.assertEqual(arrivals, sorted(arrivals))
            self.assertGreaterEqual(arrivals[1], sent[0])
            send(b"z")

        self.assertEqual(run_session(Path(sys.executable), ["-c", child], drive, with_stream=True), 65)

    def test_stream_replays_the_exact_last_byte_of_a_frame(self):
        child = r"""
import os, tty
tty.setraw(0)
def frame(column):
    os.write(1, f"\033[?2026h\033[3;{column}Hx\033[0m".encode())
    os.write(1, b"\033[?2026l")
for i in range(4):
    frame(i + 1)
    assert os.read(0, 1) == bytes([97 + i])
os.write(1, b"\033[?1049l")
"""
        def drive(screen, wait_for, send, stream):
            before = wait_for("x", 2, column=0)
            sent, frames = stream([b"a", b"b", b"c"], 1000, "x", 2, 3)
            self.assertEqual(len(sent), 3)
            received = [(frame.line(2).strip(), arrival) for frame, arrival in frames]
            self.assertEqual([text for text, _ in received], ["x", "xx", "xxx", "xxxx"])
            self.assertEqual(received[0][1], before)
            for ((_, arrived), wrote) in zip(received[1:], sent):
                self.assertGreaterEqual(arrived, wrote)
            send(b"d")

        self.assertEqual(run_session(Path(sys.executable), ["-c", child], drive, with_stream=True), 4)

    def test_title_in_the_wrong_column_cannot_acknowledge_a_move(self):
        # Keep the source title visible on the destination row, just
        # like a real drag. Only a later synchronized frame has both.
        child = r"""
import os, tty
tty.setraw(0)
def frame(column):
    os.write(1, f"\033[?2026h\033[7;{column}Hcard\033[0m\033[?2026l".encode())
frame(26)
assert os.read(0, 1) == b"x"
frame(120)
os.write(1, b"\033[?1049l")
"""
        def drive(screen, wait_for, send):
            wait_for("card", 6, column=25)
            sent = send(b"x")
            self.assertGreater(wait_for("card", 6, column=119), sent)
            self.assertEqual(screen.line(6).count("card"), 2)

        self.assertEqual(run_session(Path(sys.executable), ["-c", child], drive), 2)
