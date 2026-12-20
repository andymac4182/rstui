"""Select the same terminal grids for CPU counters and PTY playback."""

import os
import re


DEFAULT_GRID = "400x120"


def add_size_option(parser):
    parser.add_argument(
        "--size", action="append",
        help=f"COLSxROWS or 'current' for the invoking terminal. Repeat for multiple grids. "
             f"Defaults to RSTUI_BENCH_SIZE or {DEFAULT_GRID}.",
    )


def current_size():
    # Keep --size current usable when the report is piped or redirected.
    for fd in (1, 2, 0):
        try:
            cols, rows = os.get_terminal_size(fd)
        except OSError:
            continue
        if cols and rows:
            return cols, rows
    raise ValueError("run --size current from a terminal or supply COLSxROWS")


def grids(sizes):
    """Explicit sizes win over the environment. Never substitute a guessed TTY size."""
    result = []
    for size in sizes or [os.getenv("RSTUI_BENCH_SIZE", DEFAULT_GRID)]:
        if size == "current":
            cols, rows = current_size()
        elif re.fullmatch(r"[0-9]{1,5}x[0-9]{1,5}", size):
            cols, rows = map(int, size.split("x"))
        else:
            raise ValueError("supply COLSxROWS or 'current'")
        if not (80 <= cols < 65535 and 24 <= rows < 65535 and cols * rows <= 1_000_000):
            raise ValueError("select a terminal grid of at least 80x24 and at most one million cells")
        result.append((cols, rows))
    return result
