"""Drive a continuous gesture with a known position for each SGR report."""

from input_stages import frame_phases, monotonic_ns, record_event
from pty_session import run_session


CARD = "Audit widget catalog"


def pointer(x, y, phase):
    """SGR mouse reports use one-based coordinates and bit 32 for motion."""
    code, end = {"press": (0, "M"), "move": (32, "M"), "drop": (0, "m")}[phase]
    return f"\x1b[<{code};{x + 1};{y + 1}{end}".encode()


def locate(screen, text):
    for y in range(screen.height):
        x = screen.line(y).find(text)
        if x >= 0:
            return x, y
    raise RuntimeError(f"Could not locate {text!r}")


def position(i):
    """Serpentine path over empty board rows or the live chat transcript."""
    row, col = divmod(i, 280)
    return (337 - col if row % 2 else 58 + col), 27 + row


def drawer_position(i):
    """Sweep left then right. The return leg visits the skipped columns.

    Distinct positions within a sweep keep the latest report identifiable
    even when several inputs straddle a turn. Leave the initial, pickup
    and release columns out of the motion path.
    """
    n = i % 280
    return (329 - 2 * n if n < 140 else 50 + 2 * (n - 140)), 26


def preview(name, i):
    if name == "drawer":
        return "╭", 0, drawer_position(i)[0]
    x, y = position(i)
    if name == "board":
        return CARD, y + 1, x + 1
    verb = "PIN" if x >= 212 else "Drag"
    return verb + " # engineering", y, x + 1


def visible(screen, target):
    if callable(target):
        return target(screen)
    marker, row, col = target
    return screen.line(row).startswith(marker, col)


def verify(name, batches, sent, frames, previous, destination, targets=None):
    """Match each input batch to its last pointer location or the committed drop.

    Report the update and visible-response bound for every report, including
    superseded ones. Also isolate the newest report in each displayed motion.
    """
    results = {name + "_stream" + suffix: [] for suffix in
               ("_update", "_flush", "", "_latest", "_drop_update", "_drop")}
    # The last gap ends at the release. Keep the original order so
    # outliers in the driver can be matched to a specific report.
    results[name + "_stream_write_gap"] = [b - a for a, b in zip(sent, sent[1:])]
    delay = results[name + "_stream"]
    latest = results[name + "_stream_latest"]
    end = 0
    for batch in batches:
        if batch["received_ns"] + 2_000 < sent[0]:
            continue
        first = end
        end += batch["events"]
        if not (first < end <= len(sent) and batch["produced"] and batch["bracket_ns"] <= 2_000
                and sent[first] - 2_000 <= batch["received_ns"] <= batch["updated_ns"]
                <= batch["ready_ns"] <= batch["finished_ns"]
                and sent[end - 1] <= batch["updated_ns"] + 2_000):
            raise RuntimeError(f"Wrong report count or timing at {name} batch {batch['frame']}")
        dropping = end == len(sent)
        kinds = batch.get("event_kinds")
        if kinds is not None:
            expected = ["drag"] * (end - first - int(dropping))
            if dropping:
                expected.append("release")
            if kinds != expected:
                raise RuntimeError(f"Unexpected {name} event at frame {batch['frame']}")
        updates = batch.get("event_updates_ns")
        if updates is not None:
            if len(updates) != end - first or any(t + 2_000 < sent[first+j] for j, t in enumerate(updates)):
                raise RuntimeError(f"Invalid {name} event completion time at frame {batch['frame']}")
        for i in range(first, end - int(dropping)):
            if updates is not None:
                record_event(results, name + "_stream", batch, i - first, sent[i])
            results[name + "_stream_update"].append(max(0, batch["updated_ns"] - sent[i]))
            results[name + "_stream_flush"].append(max(0, batch["finished_ns"] - sent[i]))
        if dropping:
            target = destination
        elif targets is None:
            target = preview(name, end - 1)
        else:
            target = targets[(end - 1) % len(targets)]
        # Snapping can finish a batch at the already displayed slot.
        # There may be no bytes to receive. Charge these reports up
        # through the next verified change, keeping the measured handler
        # and flush of each report. No phantom repaint contributes to
        # the latest-position or phase summaries.
        if target == previous:
            continue
        for screen, arrival in frames:
            if arrival < sent[0]:
                continue
            if visible(screen, target):
                if (arrival < sent[end - 1] or arrival + 2_000 < batch["ready_ns"]
                        or visible(screen, previous)):
                    raise RuntimeError(f"Stale {name} feedback for report {end}")
                break
            if not visible(screen, previous):
                raise RuntimeError(f"Unexpected {name} position before report {end}")
        else:
            raise RuntimeError(f"Missing {name} feedback for report {end}")
        previous = target
        delay.extend(arrival - sent[i] for i in range(len(delay), end - int(dropping)))
        if dropping:
            if updates is not None:
                record_event(results, name + "_stream_drop", batch, end - first - 1, sent[-1])
            results[name + "_stream_drop_update"].append(max(0, batch["updated_ns"] - sent[-1]))
            results[name + "_stream_drop"].append(arrival - sent[-1])
            if not latest:
                raise RuntimeError("Entire gesture collapsed into the release")
            return results
        # Each displayed motion contributes one sample per phase.
        # Dispatch starts at the *first* report. Latest starts at the
        # newest report, even when several positions share this draw.
        phases = frame_phases(sent[first], [batch])
        phases["latest_update"] = max(0, batch["updated_ns"] - sent[end - 1])
        for key, value in phases.items():
            results.setdefault(name + "_stream_" + key, []).append(value)
        latest.append(delay[-1])
    raise RuntimeError("Missing drop in input trace")


def continuous_drag(binary, name, count, hz, column_scroll, stages, cpu=None):
    """No waits for matching frames between the first move and button up."""
    board = name == "board"
    drawer = name == "drawer"
    env = stages.trace_environment()
    if board or drawer:
        env.update(RSTUI_THEME="default", RSTUI_KEYMAP="Default")
    capture = {}

    def drive(screen, wait_for, send, stream):
        if board or drawer:
            wait_for("Kanban Board")
        if drawer:
            send(b"g")
            wait_for(" Settings ", 0)
            wait_for("╭", 0, column=364)
            original = screen.rows[0][364]
            send(pointer(364, 26, "press"))
            wait_for(lambda s: s.rows[0][364] != original)
            destination = "╭", 0, 332
            drop = pointer(332, 26, "drop")
            previous = "╭", 0, 335
        elif board:
            x, y = locate(screen, "Kanban Board")
            send(pointer(x, y, "press") + pointer(x, y, "drop"))
            wait_for(CARD)
            sx, sy = locate(screen, CARD)
            dx, _ = locate(screen, "In Progress")
            destination = CARD, sy + 6, dx
            send(pointer(sx, sy, "press"))
            wait_for(CARD, sy + 1, column=sx + 1)
            drop = pointer(dx + 10, 32, "drop")
            previous = CARD, 22, 90
        else:
            wait_for("LIVE", 0)
            initial = screen.line(0)
            send(pointer(5, 6, "press"))
            wait_for("Drag to the right half to pin", -1)
            destination = "PINNED  # engineering", 2, 214
            drop = pointer(257, 83, "drop")
            previous = "Drag # engineering", 21, 90

        start = (335, 26) if drawer else (89, 21)
        send(pointer(*start, "move"))
        wait_for(previous[0], previous[1], column=previous[2])
        path = drawer_position if drawer else position
        reports = [pointer(*path(i), "move") for i in range(count)]
        sent, frames = stream([*reports, drop], hz, *destination)
        if visible(screen, previous) or (board and screen.line(sy).startswith(CARD, sx)):
            raise RuntimeError("Failed to commit the drop")
        if drawer and screen.rows[0][332] != original:
            raise RuntimeError("Resize handle remained active after the release")
        if not (board or drawer) and (initial == screen.line(0) or "LIVE" not in screen.line(0)):
            raise RuntimeError("No live messages during the drag")
        capture.update(sent=sent, frames=frames, previous=previous, destination=destination)
        send(b"\x03" if drawer else b"qy" if board else b"q")

    run_session(binary, ['--inbox'] if stages.inbox else [], drive, clock=monotonic_ns, with_stream=True,
                child_env=env, column_scroll=column_scroll, cpu=cpu)
    return stream_results(name, count, hz, stages, capture, cpu)


def stream_results(name, count, hz, stages, capture, cpu=None):
    result = verify(name, stages.batches(), **capture)
    stamps = capture["sent"]
    effective = count * 1e9 / (stamps[-1] - stamps[0])
    gaps = sorted(result[name + "_stream_write_gap"])
    drawn = len(result[name + "_stream_latest"])
    if cpu is not None:
        updates = ()
        if cpu.boundaries is not None:
            updates = (result.get(name + "_stream_event_update", [])
                       + result.get(name + "_stream_drop_event_update", []))
        cpu.commit(stamps[-1] + result[name + "_stream_drop"][0], len(stamps), drawn, hz, effective,
                   writes=stamps, updates=updates)
    print(f"{name} at {hz} Hz, sent {effective:.0f}/s, {drawn} positions painted, "
          f"{count - drawn} reports shared a later position or release. "
          f"Write gaps in µs p01 {gaps[count // 100 - 1] / 1e3:.0f}, p50 {gaps[count // 2] / 1e3:.0f}, "
          f"p99 {gaps[(99 * count - 1) // 100] / 1e3:.0f}, max {gaps[-1] / 1e3:.0f}")
    return result
