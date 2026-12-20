"""Check REP decoding independently of the Rust encoder."""

import unittest

from pty_screen import Screen


class RepeatedCharacters(unittest.TestCase):
    def test_attributes_and_next_cursor_position(self):
        repeat = Screen(20, 2)
        plain = Screen(20, 2)
        repeat.draw("\x1b[1;1H\x1b[38;2;255;0;5;1m \x1b[18b\x1b[0mx\x1b[2;1H-\x1b[19b\x1b[0m")
        plain.draw("\x1b[1;1H\x1b[38;2;255;0;5;1m" + " " * 19 + "\x1b[0mx\x1b[2;1H" + "-" * 20 + "\x1b[0m")
        self.assertEqual(repeat.repeats, 2)
        self.assertEqual(repeat.rows, plain.rows)

    def test_bad_sources_and_counts(self):
        for source in ("", "ü", "a\x1b[0m", "a\x1b[1;2H"):
            with self.subTest(source=source), self.assertRaises(ValueError):
                Screen(20, 2).draw("\x1b[1;1H" + source + "\x1b[8b\x1b[0m")
        for count in ("0", "", "8;2", "20"):
            with self.subTest(count=count), self.assertRaises(ValueError):
                Screen(20, 2).draw("\x1b[1;1H " + "\x1b[" + count + "b\x1b[0m")
