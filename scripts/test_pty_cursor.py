"""Verify single-row cursor steps independently of the ANSI generator."""

import unittest

from pty_screen import Screen


class ShortMoves(unittest.TestCase):
    def test_backup_and_step_keep_the_active_style(self):
        expected = Screen(8, 8)
        actual = Screen(8, 8)
        for back in range(4):
            with self.subTest(back=back):
                start = "\x1b[1;3H\x1b[38;2;255;0;5;1mx  "
                end = "a\x1b[0m"
                expected.draw(start + f"\x1b[2;{6-back}H" + end)
                actual.draw(start + "\b" * back + "\x1b[B" + end)
                self.assertEqual(expected.rows, actual.rows)

    def test_reject_an_unknown_column_wrapping_and_bad_steps(self):
        for invalid in ("\x1b[B", "\x1b[1;1Ha\b\b\x1b[B", "\x1b[1;8Ha\x1b[B",
                        "\x1b[8;1Habc\x1b[B", "\x1b[2;1Ha\b\x1b[0m",
                        "\x1b[1;1Habcde\b\b\b\b\x1b[B", "\x1b[1;1Hx\x1b[8B"):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                Screen(8, 8).draw(invalid + "a\x1b[0m")
