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

    def test_repeated_runs_keep_their_style_and_can_be_partly_overwritten(self):
        screen = Screen(24, 2)
        # The same foreground operation must preserve different backgrounds.
        for y in (1, 2):
            screen.draw(f"\x1b[{y};1H\x1b[48;5;{y}m\x1b[38;5;7m" + "─" * 24 + "\x1b[0m")
        screen.draw("\x1b[1;5H    text    \x1b[0m")
        self.assertEqual(screen.line(0), "────    text    ────────")
        self.assertEqual(screen.line(1), "─" * 24)
        for y, row in enumerate(screen.rows, 1):
            for x, (_, style) in enumerate(row):
                want = (None, None, 0) if y == 1 and 4 <= x < 16 else ((7,), (y,), 0)
                self.assertEqual(style, want)

    def test_split_controls_and_styles_survive_separate_reads(self):
        screen = Screen(16, 2)
        data = bytearray(screen.start + b"\x1b[1;1H\x1b[48;5;8m        \x1b[")
        self.assertEqual(list(screen.frames(data)), [])
        data.extend(b"0m" + screen.finish + screen.start + b"\x1b[1;6Habc\x1b[0m" + screen.finish)
        self.assertEqual(sum(1 for _ in screen.frames(data)), 2)
        self.assertEqual(screen.line(0), "     abc        ")
        self.assertEqual(screen.rows[0][4][1], (None, (8,), 0))
        self.assertEqual(screen.rows[0][5][1], (None, None, 0))
        for tail in ("\x1b", "\x1b[", "\x1b[5J", "unfinished", "\x1b[4m"):
            with self.subTest(tail=tail), self.assertRaises(ValueError):
                screen.draw("\x1b[1;1H" + tail)

    def test_graphic_repeats_require_support_and_keep_coordinates_and_style(self):
        for glyph in ("─", "━", "▀", "▟"):
            with self.subTest(glyph=glyph):
                start, end = "\x1b[1;1H\x1b[38;5;5m", "\x1b[0mx\x1b[0m"
                encoded = start + glyph + "\x1b[18b" + end
                with self.assertRaises(ValueError):
                    Screen(20, 1).draw(encoded)
                plain = Screen(20, 1)
                plain.draw(start + glyph * 19 + end)
                compact = Screen(20, 1, graphics=True)
                compact.draw(encoded)
                self.assertEqual(compact.graphic_repeats, 1)
                self.assertEqual(compact.rows, plain.rows)
        for glyph in ("ü", "中", "🦀", "\u0300"):
            with self.subTest(glyph=glyph), self.assertRaises(ValueError):
                Screen(20, 1, graphics=True).draw("\x1b[1;1H" + glyph + "\x1b[8b\x1b[0m")

    def test_bad_sources_and_counts(self):
        for source in ("", "ü", "a\x1b[0m", "a\x1b[1;2H"):
            with self.subTest(source=source), self.assertRaises(ValueError):
                Screen(20, 2).draw("\x1b[1;1H" + source + "\x1b[8b\x1b[0m")
        for count in ("0", "", "8;2", "20"):
            with self.subTest(count=count), self.assertRaises(ValueError):
                Screen(20, 2).draw("\x1b[1;1H " + "\x1b[" + count + "b\x1b[0m")
