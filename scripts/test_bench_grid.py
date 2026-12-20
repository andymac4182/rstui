"""Check the grid used by the PTY and CPU drivers without needing a TTY."""

import argparse
import os
import unittest
from unittest.mock import patch

from bench_grid import add_size_option, grids


class GridTests(unittest.TestCase):
    def selected(self, *cli):
        parser = argparse.ArgumentParser()
        add_size_option(parser)
        return grids(parser.parse_args(cli).size)

    def test_defaults_and_overrides(self):
        with patch.dict(os.environ):
            os.environ.pop("RSTUI_BENCH_SIZE", None)
            self.assertEqual(self.selected(), [(400, 120)])
            os.environ["RSTUI_BENCH_SIZE"] = "284x92"
            self.assertEqual(self.selected(), [(284, 92)])
            self.assertEqual(self.selected("--size", "80x24", "--size", "400x120"),
                             [(80, 24), (400, 120)])

    def test_current_follows_an_attached_terminal_when_output_is_piped(self):
        with patch("os.get_terminal_size", side_effect=[OSError(), (0, 0), (357, 101)]):
            self.assertEqual(grids(["current"]), [(357, 101)])
        with patch("os.get_terminal_size", side_effect=OSError()):
            with self.assertRaisesRegex(ValueError, "from a terminal"):
                grids(["current"])

    def test_checked_bounds_match_the_headless_driver(self):
        self.assertEqual(grids(["1000x1000"]), [(1000, 1000)])
        for value in ["79x120", "400x23", "0x0", "abc", "1001x1000", "400x120x2"]:
            with self.subTest(value=value), self.assertRaises(ValueError):
                grids([value])
