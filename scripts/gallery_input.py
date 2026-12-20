"""Verify table, drawer and calendar gestures against the final cells in a PTY frame."""

from drag_stream import locate, pointer
from pty_session import run_session


CALENDARS = ("day", "week", "month", "agenda")
GESTURES = ("column", "divider", "drawer", *CALENDARS)
APPOINTMENT = "Team standup"


# This 400×120 gallery opens May 2026. Keep explicit expectations
# independent of the application's own hit-testing implementation:
# original title, then (pointer, preview title, final title) in each
# direction. A second appointment shares the later day and week slot,
# shifting the committed title to its own overlap column.
SLOTS = {
    "day": ((30, 26), ((86, 19), (31, 20), (30, 19)), ((243, 91), (31, 91), (214, 90))),
    "week": ((242, 26), ((86, 19), (84, 19), (83, 18)), ((243, 91), (243, 91), (268, 90))),
    "month": ((240, 43), ((86, 31), (78, 25), (81, 26)), ((243, 91), (237, 79), (240, 79))),
    "agenda": ((39, 11), ((39, 9), (24, 9), (39, 9)), ((39, 14), (24, 14), (39, 11))),
}


def appointment(screen, cell):
    x, y = cell
    return screen.line(y).startswith(APPOINTMENT, x)


def gesture(screen, name, reverse, *, first=True):
    """Return start, target and checks for the press, preview and release."""
    if name == "drawer":
        start = screen.line(0).rfind("╭")
        stop = 364 if reverse else 332
        if start != (332 if reverse else 364):
            raise RuntimeError(f"Unexpected settings edge at {start}")
        initial = screen.rows[0][start]
        return ((start, 26), (stop, 26),
                lambda s: s.rows[0][start] != initial,
                lambda s: s.rows[0][stop][0] == "╭" and s.rows[0][stop] != initial,
                lambda s: s.rows[0][stop] == initial)
    if name in ("divider", "column"):
        y = 3
        header = screen.line(y)
        if name == "divider":
            x = header.index("role") - 1
            stop = x + (-3 if reverse else 3)
            return ((x, y), (stop, y),
                    lambda s: s.rows[y][x][0] == "│",
                    lambda s: s.rows[y][stop][0] == "│" and s.rows[y][x][0] != "│",
                    lambda s: s.rows[y][stop][0] != "│" and s.line(y).startswith("role", stop + 1))
        x = header.index("name")
        stop = header.index("role" if reverse else "team")
        original = screen.rows[y][x]
        target = screen.rows[y][stop]

        def reordered(s):
            row = s.line(y)
            if not all(label in row for label in ("name", "role", "team")):
                return False
            a, b, c = (row.index(label) for label in ("name", "role", "team"))
            return (a < b < c if reverse else b < c < a) and s.line(y + 1).startswith("Ada", a)

        return ((x, y), (stop, y),
                lambda s: s.rows[y][x] != original,
                lambda s: s.rows[y][stop] != target and s.rows[y][x][1] != s.rows[y][stop][1],
                reordered)

    origin, forward, back = SLOTS[name]
    start = origin if first else (forward if reverse else back)[2]
    end, ghost, destination = back if reverse else forward
    if not appointment(screen, start):
        raise RuntimeError(f"Missing {name} appointment at {start}")
    if name == "agenda":
        label = "1:1 with Sam" if reverse else "Sprint planning"
        if not screen.line(end[1]).startswith(label, end[0]):
            raise RuntimeError(f"Missing {name} target {label!r} at {end}")
    x, y = start
    initial = screen.rows[y][x]

    def preview(s):
        return appointment(s, start) and appointment(s, ghost)

    def moved(s):
        return appointment(s, destination) and not (appointment(s, start) or appointment(s, ghost))

    return start, end, lambda s: s.rows[y][x] != initial, preview, moved


def exercise(binary, name, warmup, count, stages, options, column_scroll):
    samples = {}

    def drive(screen, wait_for, send):
        wait_for("Kanban Board")
        if name == "drawer":
            send(b"g")
            wait_for(" Settings ", 0)
        else:
            calendar = name in CALENDARS
            x, y = locate(screen, "Calendar" if calendar else "Data Grid")
            send(pointer(x, y, "press") + pointer(x, y, "drop"))
            if calendar:
                wait_for(APPOINTMENT)
                if name != "month":
                    send(name[0].encode())
                wait_for(f" {name.title()} ", 3)
            else:
                wait_for("name", 3)

        for i in range(warmup + count):
            start, target, press, preview, release = gesture(screen, name, i % 2, first=i == 0)
            for phase, pos, visible in (("press", start, press), ("move", target, preview),
                                        ("drop", target, release)):
                action = f"{name}_{phase}"
                if visible(screen):
                    raise RuntimeError(f"Already saw {action} before cycle {i}")
                sent = send(pointer(*pos, phase))
                arrived = wait_for(visible)
                if arrived <= sent:
                    raise RuntimeError(f"Stale {action} response")
                if i >= warmup:
                    samples.setdefault(action, []).append(arrived - sent)
                    if stages:
                        stages.record(action, sent, arrived)
        # A cancelled drag should restore the original grip and remove
        # the preview. Include the interrupted inputs in the heap check.
        start, target, press, preview, release = gesture(screen, name, (warmup + count) % 2, first=False)
        x, y = start
        original = screen.rows[y][x]
        send(pointer(*start, "press"))
        wait_for(press)
        send(pointer(*target, "move"))
        wait_for(preview)
        send(b"\x1b")
        wait_for(lambda s: s.rows[y][x] == original and not (press(s) or preview(s) or release(s)))
        # A bare q is text on screens with editable content. No selection
        # is active, so Ctrl+C exits in both the screen and drawer contexts.
        send(b"\x03")

    run_session(binary, [], drive, minimum=2 + (warmup + count) * 3,
                column_scroll=column_scroll, **options)
    return samples
