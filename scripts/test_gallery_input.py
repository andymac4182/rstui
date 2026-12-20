import unittest

from gallery_input import APPOINTMENT, gesture
from pty_screen import Screen, DEFAULT


class GalleryTests(unittest.TestCase):
    def setUp(self):
        self.screen = Screen(400, 120)

    def text(self, x, y, value, style=DEFAULT):
        self.screen.rows[y][x:x+len(value)] = [(c, style) for c in value]

    def test_calendar_needs_a_preview_and_one_new_copy_after_release(self):
        s = self.screen
        self.text(364, 0, "Moved " + APPOINTMENT)
        self.text(240, 43, APPOINTMENT)
        start, end, press, preview, drop = gesture(s, "month", False)
        self.assertEqual((start, end), ((240, 43), (86, 31)))
        self.assertFalse(press(s))
        self.text(240, 43, "T", (None, None, 64))
        self.assertTrue(press(s))
        self.assertFalse(preview(s))
        self.text(78, 25, APPOINTMENT)
        self.assertTrue(preview(s))
        self.assertFalse(drop(s))
        self.text(240, 43, " " * len(APPOINTMENT))
        # A leftover ghost or a title at the wrong date is insufficient.
        self.assertFalse(drop(s))
        self.text(78, 25, " " * len(APPOINTMENT))
        self.text(240, 79, APPOINTMENT)
        self.assertFalse(drop(s))
        self.text(240, 79, " " * len(APPOINTMENT))
        self.text(81, 26, APPOINTMENT)
        self.assertTrue(drop(s))

    def test_column_validates_both_order_and_first_row(self):
        s = self.screen
        self.text(24, 3, "name     role         team")
        _, _, press, move, drop = gesture(s, "column", False)
        self.assertFalse(press(s))
        self.text(24, 3, "n", (None, None, 1))
        self.assertTrue(press(s))
        self.assertFalse(move(s))
        self.text(46, 3, "t", (None, None, 2))
        self.assertTrue(move(s))
        self.assertFalse(drop(s))
        self.text(24, 3, "role         team       name")
        self.assertFalse(drop(s))
        self.text(48, 4, "Ada")
        self.assertTrue(drop(s))

    def test_drawer_release_requires_cleared_highlight(self):
        s = self.screen
        self.text(364, 0, "╭")
        _, _, press, move, drop = gesture(s, "drawer", False)
        self.assertFalse(press(s))
        self.text(364, 0, "╭", (None, None, 1))
        self.assertTrue(press(s))
        self.text(364, 0, " ")
        self.text(332, 0, "╭", (None, None, 1))
        self.assertTrue(move(s))
        self.assertFalse(drop(s))
        self.text(332, 0, "╭")
        self.assertTrue(drop(s))
