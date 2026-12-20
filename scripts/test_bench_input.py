"""Input timing checks, independent of machine speed."""

import runpy
import sys
import unittest
from pathlib import Path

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
