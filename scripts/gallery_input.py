"""Verify table, drawer and calendar gestures against the final cells in a PTY frame."""

from drag_stream import locate, pointer, stream_results
from input_stages import monotonic_ns
from pty_session import run_session


APPOINTMENT = "Team standup"
CALENDARS = ("day", "week", "month", "agenda")
GROUPS = {"table": ("column", "divider"), "calendar": CALENDARS}
GESTURES = (*GROUPS["table"], "drawer", *CALENDARS)


def gallery_cases(only, streaming):
    """Keep the default motion run on the board and live chat."""
    if only is None:
        return () if streaming else GESTURES
    return GROUPS.get(only, (only,) if only in GESTURES else ())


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


def open_gallery(screen, wait_for, send, name):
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


def exercise(binary, name, warmup, count, stages, options, column_scroll):
    samples = {}

    def drive(screen, wait_for, send):
        open_gallery(screen, wait_for, send, name)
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


# Each pair is a pointer and the independently expected top-left of
# its preview at 400x120. The endpoints round to time slots or dates.
PREVIEWS = {
    "day": tuple(((86, y), (31, top)) for y, top in
                 [(19, 20), (37, 37), (42, 42), (48, 48), (53, 53),
                  (61, 62), (72, 72), (81, 81), (88, 88), (91, 91)]),
    "week": tuple(((86, y), (84, top)) for y, top in
                  [(19, 19), (37, 36), (42, 41), (48, 48), (53, 53),
                   (61, 60), (72, 72), (81, 81), (88, 88), (91, 91)]),
    "month": (((86, 31), (78, 25)), ((243, 91), (237, 79))),
    "agenda": (((39, 9), (24, 9)), ((39, 14), (24, 14))),
}


def motion_path(screen, name, start):
    """Check the grabbed item's original location and each preview."""
    if name in PREVIEWS:
        return [(point, lambda s, p=ghost: appointment(s, start) and appointment(s, p))
                for point, ghost in PREVIEWS[name]]
    x, y = start
    if name == "column":
        selected = screen.rows[y][x][1]
        stops = [screen.line(y).index(label) for label in ("role", "team", "active")]
        return [((col, y), lambda s, col=col: s.rows[y][col][1] == selected and
                 s.rows[y][x][1] != selected) for col in stops]
    if name == "divider":
        return [((col, y), lambda s, col=col: s.rows[y][col][0] == "│" and
                 s.rows[y][x][0] != "│") for col in range(x - 4, x + 7) if col != x]
    raise ValueError(f"Unknown gallery gesture {name}")


def continuous_gallery(binary, name, count, hz, column_scroll, stages, cpu=None):
    """Send fixed-rate movements until one verified release."""
    capture = {}

    def drive(screen, wait_for, send, stream):
        open_gallery(screen, wait_for, send, name)
        start, destination, press, _, released = gesture(screen, name, False)
        send(pointer(*start, "press"))
        wait_for(press)
        path = motion_path(screen, name, start)
        initial, prior = path[-1]
        send(pointer(*initial, "move"))
        wait_for(prior)
        reports = [pointer(*path[i % len(path)][0], "move") for i in range(count)]
        reports.append(pointer(*destination, "drop"))
        sent, frames = stream(reports, hz, released)
        if any(matches(screen) for _, matches in path):
            raise RuntimeError(f"Stale {name} preview after release")
        capture.update(sent=sent, frames=frames, previous=prior,
                       destination=released, targets=[check for _, check in path])
        send(b"\x03")

    env = stages.trace_environment()
    env.update(RSTUI_THEME="default", RSTUI_KEYMAP="Default")
    run_session(binary, [], drive, clock=monotonic_ns, with_stream=True,
                child_env=env, column_scroll=column_scroll, cpu=cpu)
    return stream_results(name, count, hz, stages, capture, cpu)
