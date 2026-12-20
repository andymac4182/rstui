"""Check per-kind input history, key handling and the restored gallery at 400×120."""

import re
from drag_stream import CARD, locate, pointer, position
from pty_session import run_session


def verify_counts(lines):
    """A busy drag must not evict earlier presses or releases."""
    for kind, reports in (("Drag", 256), ("Press", 2), ("Release", 2)):
        if not any(re.search(rf"\b{kind}\s+{reports}\s+\d", line) for line in lines):
            raise RuntimeError(f"Expected {reports} {kind} reports in DevTools")


def devtools(binary, stages, options, column_scroll):
    timings = {}

    def drive(screen, wait_for, send):
        wait_for("Kanban Board")
        x, y = locate(screen, "Kanban Board")
        send(pointer(x, y, "press") + pointer(x, y, "drop"))
        wait_for(CARD)
        sx, sy = locate(screen, CARD)
        dx, _ = locate(screen, "In Progress")

        def step(name, keys, marker, row=None, column=None, kind="key"):
            if row is None and screen.contains(marker):
                raise RuntimeError(f"Stale marker before {name}")
            sent = send(keys)
            # Full-screen searching before the first PTY read would
            # delay the writer. The callable runs only on *new* frames.
            arrived = (wait_for(lambda view: view.contains(marker)) if row is None
                       else wait_for(marker, row, column=column))
            if arrived <= sent:
                raise RuntimeError(f"Stale {name} response")
            timings.setdefault(name, []).append(arrived - sent)
            stages.record(name, sent, arrived, expected=[kind])

        step("events_press", pointer(sx, sy, "press"), CARD, sy + 1, sx + 1, "press")
        for i in range(300):
            x, y = position(i)
            step("events_drag", pointer(x, y, "move"), CARD, y + 1, x + 1, "drag")
        step("events_drop", pointer(dx + 10, 32, "drop"), CARD, sy + 6, dx, "release")
        step("events_open", b"\x1b[24~", "DevTools")
        step("events_tab", b"3", "Individual reports")
        verify_counts([screen.line(y) for y in range(120)])
        if screen.contains(CARD):
            raise RuntimeError("Board text leaked through the overlay")
        for key, label in [(b"1", "Active FPS"), (b"2", "live heap"),
                           (b"4", "frames recorded"), (b"3", "Individual reports")]:
            step("events_tab", key, label)
        step("events_close", b"\x1b[24~", "Kanban Board")
        if not screen.line(sy + 6).startswith(CARD, dx) or screen.contains("Individual reports"):
            raise RuntimeError("Closing DevTools did not restore the moved card")
        send(b"\x03")

    run_session(binary, [], drive, minimum=310, column_scroll=column_scroll, **options)
    return timings
