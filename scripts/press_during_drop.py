"""Measure a press overlapping the previous drop's terminal output."""

import time

from drag_stream import pointer
from input_stages import monotonic_ns
from pty_session import run_session


def press_during_drop(binary, stages, count, hold_ms, options, moves=0, drop=False, live=False,
                      regrab=False, key=False):
    """Pause the reader at the start of a 400×120 two-room repaint."""
    action = "pin_follow_drop" if drop else "pin_follow" if moves else "pin_after_drop"
    expected = ["press"] + ["drag"] * moves + (["release"] if drop else [])
    if regrab:
        # Keep the second label visible. A single screen check can then
        # prove both the first drop and the next drag were applied.
        action = "pin_key_regrab" if key else "pin_regrab"
        if key:
            expected.append("key")
        expected.extend(("press", "drag"))
    arrivals = []
    holds = []
    lead = []
    live = live or stages.inbox

    def drive(screen, wait_for, send, begin_frame):
        wait_for("LIVE", 0)
        send(b" ")
        wait_for("PAUSED", 0)
        for _ in range(count):
            send(pointer(5, 6, "press"))
            wait_for("Drag to the right half", -1)
            send(pointer(257, 83, "move"))
            wait_for("PIN # engineering", 83, column=258)
            # Resume only when the first drop starts. Prior room updates
            # cannot be mistaken for that drop's frame marker.
            send(pointer(257, 83, "drop") + (b" " if live else b""))
            # Read just the synchronized-update marker. This unambiguously
            # puts the next press in a new input batch. The device may
            # buffer the entire output or stall partway through it.
            begin_frame()
            if live:
                # Give the worker or timer time to deliver a batch.
                # The first tick just arms the producer clock.
                resumed = monotonic_ns()
                time.sleep(0.005)
            writes = [send(pointer(5, 7, "press"))]
            if live:
                lead.append(writes[0] - resumed)
            for n in range(1, len(expected)):
                # Keep a fixed 1 kHz schedule even if the host wakes late.
                until = writes[0] + n * 1_000_000
                while monotonic_ns() < until:
                    pass
                if key and n == moves + 2:
                    writes.append(send(b"\x1b[B"))  # Next channel before taking the pointer again.
                elif n == moves + 2 + int(key):
                    writes.append(send(pointer(5, 8, "press")))
                elif n == moves + 3 + int(key):
                    writes.append(send(pointer(299, 82, "move")))
                elif n > moves:
                    writes.append(send(pointer(250 + moves, 80, "drop")))
                else:
                    writes.append(send(pointer(250 + n, 80, "move")))
            remaining = writes[0] + hold_ms * 1_000_000 - monotonic_ns()
            if remaining > 0:
                time.sleep(remaining / 1e9)
            holds.append(monotonic_ns() - writes[0])

            def matches(view):
                if regrab:
                    if key and not view.line(2).startswith("# announcements", 26):
                        return False
                    return ("PINNED  # design" in view.line(2)
                            and view.line(82).startswith("PIN # random", 300))
                if drop:
                    return "PINNED  # design" in view.line(2) and "p unpin" in view.line(-1)
                if "PINNED  # engineering" not in view.line(2):
                    return False
                if moves:
                    return view.line(80).startswith("PIN # design", 251 + moves)
                return "Drag to the right half" in view.line(-1)

            arrived = wait_for(matches)
            if arrived <= writes[-1] or ("LIVE" if live else "PAUSED") not in screen.line(0):
                raise RuntimeError("Missing fresh drag after channel drop")
            arrivals.append(arrived - writes[-1])
            if moves:
                stages.record_gesture(action, writes, arrived, expected)
            else:
                stages.record(action, writes[0], arrived, 1, expected=expected)
            if live:
                send(b" ")
                wait_for("PAUSED", 0)
            if not drop or regrab:
                send(pointer(16, 21, "drop"))
                wait_for("p unpin", -1)
            if key:
                send(b"\x1b[A")
                wait_for("# general", 2, column=26)
            send(b"p")
            wait_for("p pin channel", -1)
        send(b"q")

    run_session(binary, ["--inbox"] if stages.inbox else [], drive, minimum=2 + count * (5 if drop else 6),
                with_frame_start=True, **options)
    result = {action: arrivals, "pin_reader_hold": holds}
    if live:
        result["pin_reader_lead"] = lead
    return result
