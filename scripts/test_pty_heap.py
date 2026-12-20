"""Check every heap counter in the terminal playback report."""

from pathlib import Path
import runpy
import unittest


parse = runpy.run_path(str(Path(__file__).with_name("bench-pty.py")))["parse_summary"]


class PlaybackTests(unittest.TestCase):
    def test_require_all_heap_counters(self):
        good = (b"1000 frames in 0.011s, 90909.0 fps, 0 allocation calls, 0 bytes, "
                b"p99 work 12.43us, 0 reallocations, 0 deallocations")
        self.assertEqual(parse("test", good), (90909.0, 0, 0, 0, 0))
        for label in [b"allocation calls", b"bytes", b"reallocations", b"deallocations"]:
            with self.subTest(label=label), self.assertRaisesRegex(RuntimeError, "heap activity"):
                parse("test", good.replace(b"0 " + label, b"1 " + label))
        with self.assertRaisesRegex(RuntimeError, "missing frame or heap"):
            parse("test", good.split(b", 0 reallocations")[0])
