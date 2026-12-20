"""Measure a press overlapping the previous drop's terminal output."""

import time

from drag_stream import pointer
from input_stages import monotonic_ns
from pty_session import run_session


def press_during_drop(binary, stages, count, hold_ms, options):
    """Pause the reader at the start of a 400×120 two-room repaint."""
    arrivals = []
    holds = []

    def drive(screen, wait_for, send, begin_frame):
        wait_for("LIVE", 0)
        send(b" ")
        wait_for("PAUSED", 0)
        for _ in range(count):
            send(pointer(5, 6, "press"))
            wait_for("Drag to the right half", -1)
            send(pointer(257, 83, "move"))
            wait_for("PIN # engineering", 83, column=258)
            send(pointer(257, 83, "drop"))
            # Read just the synchronized-update marker. This unambiguously
            # puts the next press in a new input batch. The device may
            # buffer the entire output or stall partway through it.
            begin_frame()
            sent = send(pointer(5, 7, "press"))
            if hold_ms:
                time.sleep(hold_ms / 1000)
            holds.append(monotonic_ns() - sent)
            arrived = wait_for(lambda v: "PINNED  # engineering" in v.line(2)
                               and "Drag to the right half" in v.line(-1))
            if arrived <= sent or "PAUSED" not in screen.line(0):
                raise RuntimeError("Missing fresh press after channel drop")
            arrivals.append(arrived - sent)
            stages.record("pin_after_drop", sent, arrived, 1, expected=["press"])
            send(pointer(16, 21, "drop"))
            wait_for("p unpin", -1)
            send(b"p")
            wait_for("p pin channel", -1)
        send(b"q")

    run_session(binary, [], drive, minimum=2 + count * 6, with_frame_start=True, **options)
    return {"pin_after_drop": arrivals, "pin_reader_hold": holds}
