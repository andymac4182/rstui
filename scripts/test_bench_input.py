"""Input timing checks, independent of machine speed."""

import runpy
import tempfile
import sys
import unittest
from pathlib import Path

from input_stages import InputStages
from pty_session import run_session


DRIVER = runpy.run_path(str(Path(__file__).with_name("bench-input.py")))


class InputTests(unittest.TestCase):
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
            for count in (31, 33):
                stages = InputStages(path)
                stages.record("burst", 10000, 20000, count)
                with self.assertRaises(RuntimeError):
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
