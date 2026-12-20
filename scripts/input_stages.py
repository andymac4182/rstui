import csv
import time
from bisect import bisect_left


def monotonic_ns():
    """The exact same clock ID used by the Rust trace, including on macOS."""
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC)


def frame_phases(sent, batches):
    """Break down a batch or a burst sharing a single initial write time."""
    dispatch = max(0, batches[0]["received_ns"] - sent)
    phases = {
        "dispatch": dispatch,
        "handle": sum(b["updated_ns"] - b["received_ns"] for b in batches),
        "settle": sum(b["ready_ns"] - b["updated_ns"] for b in batches),
        "draw": sum(b["finished_ns"] - b["ready_ns"] for b in batches),
    }
    # Only recent binaries expose observer boundaries and view duration.
    if any("previous_end_ns" in b or "view_ns" in b for b in batches):
        for b in batches:
            if (not 0 <= b.get("previous_end_ns", -1) <= b["received_ns"]
                    or not 0 <= b.get("view_ns", -1) <= b["finished_ns"] - b["ready_ns"]):
                raise RuntimeError(f"Invalid frame phases at batch {b['frame']}")
        busy = max(0, batches[0]["previous_end_ns"] - sent)
        view = sum(b["view_ns"] for b in batches)
        phases.update(busy=busy, pickup=dispatch - busy, view=view, backend=phases["draw"] - view)
    return phases


# Start and end of each phase before the current input batch. Only
# durations that overlap the individual PTY write count toward its delay.
PRIOR_ENDS = ("prior_start_ns", "prior_ready_ns", "prior_view_start_ns",
              "prior_view_end_ns", "prior_finished_ns", "previous_end_ns")
PRIOR_PHASES = ("older", "logic", "setup", "view", "output", "observer")
PRIOR_CAUSES = ("input", "messages", "commands", "tick", "other")


def record_event(results, action, batch, index, sent):
    """Charge each report only for work that happened after its own write."""
    done = batch["event_updates_ns"][index]

    def sample(key, value):
        results.setdefault(f"{action}_event_{key}", []).append(value)

    sample("update", max(0, done - sent))
    if "event_starts_ns" not in batch or "previous_end_ns" not in batch:
        return
    # A later report can arrive part-way through a paint or the
    # previous handler. Boundaries are clamped to its write time.
    idle = max(sent, batch["previous_end_ns"])
    previous = max(idle, batch["event_updates_ns"][index - 1]) if index else idle
    start = max(sent, batch["event_starts_ns"][index])
    sample("busy", idle - sent)
    if "prior_cause" in batch:
        end = sent
        for name, key in zip(PRIOR_PHASES, PRIOR_ENDS):
            # With no previous batch, assign all pre-initialization
            # waiting to "older", leaving the other phases empty.
            boundary = idle if batch["prior_cause"] == "none" else max(sent, batch[key])
            sample("prior_" + name, boundary - end)
            end = boundary
        duration = idle - max(sent, batch["prior_start_ns"])
        for cause in PRIOR_CAUSES:
            sample("prior_" + cause, duration if cause == batch["prior_cause"] else 0)
    sample("earlier", previous - idle)
    sample("pickup", start - previous)
    sample("handle", max(0, done - start))


def parse_batch(row):
    starts = row.pop("event_starts_ns", None)
    tags = row.pop("event_kinds", None)
    stamps = row.pop("event_updates_ns", None)
    cause = row.pop("prior_cause", None)
    batch = {key: int(value) for key, value in row.items()}
    if cause is not None or any(key in batch for key in PRIOR_ENDS[:-1]):
        if cause not in (*PRIOR_CAUSES, "none") or any(key not in batch for key in PRIOR_ENDS):
            raise RuntimeError("Incomplete preceding frame")
        times = [0, *(batch[k] for k in PRIOR_ENDS), batch["received_ns"]]
        if times != sorted(times) or (cause == "none" and batch["prior_finished_ns"]):
            raise RuntimeError(f"Invalid preceding frame at batch {batch['frame']}")
        batch["prior_cause"] = cause
    if stamps is not None:
        try:
            values = [int(stamp) for stamp in stamps.split()]
        except ValueError as exc:
            raise RuntimeError(f"Invalid handler time at frame {batch['frame']}") from exc
        if (not values or len(values) != batch["events"] or values != sorted(values)
                or values[0] < batch["received_ns"] or values[-1] != batch["updated_ns"]):
            raise RuntimeError(f"Invalid handler times at frame {batch['frame']}")
        batch["event_updates_ns"] = values
    if starts is not None:
        try:
            decoded = [int(stamp) for stamp in starts.split()]
        except ValueError as exc:
            raise RuntimeError(f"Invalid handler start at frame {batch['frame']}") from exc
        if (stamps is None or len(decoded) != len(values) or decoded[0] != batch["received_ns"]
                or any(start < prior or start > end for prior, start, end in
                       zip([batch["received_ns"], *values[:-1]], decoded, values))):
            raise RuntimeError(f"Invalid handler starts at frame {batch['frame']}")
        batch["event_starts_ns"] = decoded
    if tags is not None:
        kinds = tags.split()
        if stamps is None or len(kinds) != batch["events"]:
            raise RuntimeError(f"Invalid event classes at frame {batch['frame']}")
        batch["event_kinds"] = kinds
    return batch


class InputStages:
    """Match a PTY write and verified frame to every intervening Rust input batch."""

    def __init__(self, path, *, check_allocations=False, check_events=False, async_runtime=False, inbox=False):
        self.path = path
        self.steps = []
        self.check_allocations = check_allocations
        self.check_events = check_events
        self.async_runtime = async_runtime
        self.inbox = inbox
        self.checked_batches = 0
        self.checked_reports = 0
        self.last_frame = -1

    def trace_environment(self):
        # A sync-only legacy binary must never be timed as async.
        name = "RSTUI_ASYNC_INPUT_TRACE" if self.async_runtime else "RSTUI_INPUT_TRACE"
        return {name: str(self.path)}

    def audit(self, action, batch):
        """Include first use, warmup, every part of a split burst and exit."""
        fields = ("allocations", "allocated_bytes", "deallocations", "net_live_bytes", "reallocations")
        if not all(k in batch for k in fields):
            raise RuntimeError(f"Missing allocation counters for {action}. Rebuild the input examples")
        if batch["frame"] <= self.last_frame:
            raise RuntimeError(f"Input frame counted twice for {action}")
        if any(batch[key] for key in fields):
            detail = ", ".join(f"{key}={batch[key]}" for key in fields)
            raise RuntimeError(f"Heap activity in {action} frame {batch['frame']}, {detail}")
        self.last_frame = batch["frame"]
        self.checked_batches += 1
        self.checked_reports += batch["events"]

    def report(self, name):
        if self.check_allocations:
            if not self.checked_batches:
                raise RuntimeError(f"No {name} input batches checked")
            print(f"{name} checked {self.checked_batches} input batches, {self.checked_reports} reports, "
                  "0 allocations, 0 allocated bytes, 0 deallocations, 0 reallocations")

    def deliveries(self):
        with self.path.with_suffix(".inbox.csv").open(newline="") as stream:
            row, = csv.DictReader(stream)
        counts = {k: int(row[k]) for k in ("received", "queued", "sent", "full", "elapsed_ns")}
        if (min(counts.values()) < 0 or not counts["elapsed_ns"] or not counts["received"]
                or counts["sent"] != counts["received"] + counts["queued"]
                or counts["queued"] > 4096):
            raise RuntimeError(f"Missing or invalid chat deliveries: {counts}")
        heap = ("allocations", "allocated_bytes", "deallocations", "reallocations")
        if any(k not in row for k in heap):
            raise RuntimeError("Missing chat session heap counters. Rebuild the input examples")
        totals = {k: int(row[k]) for k in heap}
        if min(totals.values()) < 0 or (self.check_allocations and any(totals.values())):
            raise RuntimeError(f"Heap activity in the live chat session: {totals}")
        counts.update(totals)
        counts["rate"] = counts["received"] * 1e9 / counts["elapsed_ns"]
        return counts

    def record(self, action, sent, arrived, reports=1, *, resumed=None, expected=None):
        self.steps.append((action, sent, arrived, reports, resumed, expected, None))

    def record_gesture(self, action, writes, arrived, expected):
        """Time each report separately and the last write to matching feedback."""
        if (not writes or list(writes) != sorted(writes) or writes[-1] >= arrived
                or len(writes) != len(expected)):
            raise ValueError("Invalid gesture reports or write times")
        self.steps.append((action, writes[0], arrived, len(writes), None, expected, tuple(writes)))

    def batches(self):
        with self.path.open(newline="") as trace:
            batches = [parse_batch(row) for row in csv.DictReader(trace)]
        if self.check_events and (not batches or any("event_updates_ns" not in b for b in batches)):
            raise RuntimeError(f"Missing per-event updates for {self.path.stem}")
        times = [b["received_ns"] for b in batches]
        if times != sorted(times):
            raise RuntimeError("Input trace is out of order")
        if self.check_allocations:
            for batch in batches:
                self.audit(self.path.stem, batch)
        return batches

    def totals(self):
        batches = self.batches()
        times = [b["received_ns"] for b in batches]
        # The Mac's CLOCK_MONOTONIC has microsecond resolution. Reject
        # wide calibration brackets and offsets outside this uncertainty.
        resolution = round(time.clock_getres(time.CLOCK_MONOTONIC) * 1e9)
        results = {}
        end = 0
        for step, item in enumerate(self.steps):
            stage, sent, arrived, reports, resumed, expected, writes = item
            first = bisect_left(times, sent - resolution - 1000, lo=end)
            i = first
            resize = stage.startswith("board_resize_") and batches and "event_kinds" in batches[0]
            resize_event = None
            if resize:
                # Terminal::draw can see new dimensions on a tick, ahead
                # of SIGWINCH dispatch. Match the actual resize handler by
                # size, even if the following mouse release shares its draw.
                target = "resize-" + stage.removeprefix("board_resize_")
                stop = len(batches)
                if step + 1 < len(self.steps):
                    stop = bisect_left(times, self.steps[step + 1][1] - resolution - 1000, lo=first)
                matches = [(j, k) for j in range(first, stop)
                           for k, tag in enumerate(batches[j]["event_kinds"]) if tag.startswith("resize-")]
                if len(matches) != 1:
                    raise RuntimeError(f"Expected one {target} report, found {len(matches)}")
                first, resize_event = matches[0]
                if batches[first]["event_kinds"][resize_event] != target:
                    raise RuntimeError(f"Wrong resize dimensions for {stage}")
                i = first
                reports = batches[first]["events"]
            while reports > 0:
                if i == len(batches) or (not resize and times[i] > arrived + resolution + 1000):
                    raise RuntimeError(f"Missing {stage} input batch")
                b = batches[i]
                if (not 0 < b["events"] <= reports or b["bracket_ns"] > 2000
                        or not b["received_ns"] <= b["updated_ns"] <= b["ready_ns"] <= b["finished_ns"]):
                    raise RuntimeError(f"Invalid timing or report count for {stage} at frame {b['frame']}")
                reports -= b["events"]
                i += 1
            end = i
            last = batches[end - 1]
            if expected is not None:
                actual = [kind for batch in batches[first:end] for kind in batch.get("event_kinds", [])]
                if actual != expected:
                    raise RuntimeError(f"Expected {expected} for {stage}, saw {actual}")
            if resumed is not None:
                if not sent <= resumed < arrived or times[first] + resolution + 1000 < resumed:
                    raise RuntimeError(f"Report decoded before the second {stage} write")
                results.setdefault(stage + "_wire_gap", []).append(resumed - sent)
                results.setdefault(stage + "_after_gap", []).append(max(0, last["updated_ns"] - resumed))
            if not last["produced"] or (not resize and last["ready_ns"] > arrived + resolution + 1000):
                raise RuntimeError(f"Missing {stage} update before verified screen change")
            if writes is not None:
                # Multiple writes may share a redraw. Time each update
                # from its own report, then time the final feedback from
                # the last write. Never charge intentional gaps as delay.
                if len(writes) > 1:
                    results.setdefault(stage + "_write_gap", []).extend(
                        b - a for a, b in zip(writes, writes[1:]))
                stamps = iter(writes)
                for b in batches[first:end]:
                    if "event_starts_ns" not in b:
                        raise RuntimeError("Rebuild with per-event timing to measure gestures")
                    for j, start in enumerate(b["event_starts_ns"]):
                        write = next(stamps)
                        if start + resolution + 1000 < write:
                            raise RuntimeError(f"Input preceded the corresponding {stage} write")
                        record_event(results, stage, b, j, write)
                for phase, key in (("update", "updated_ns"), ("ready", "ready_ns"), ("flush", "finished_ns")):
                    results.setdefault(f"{stage}_{phase}", []).append(max(0, last[key] - writes[-1]))
                continue
            # A writer can return from flush after the PTY read completes.
            # Keep those two boundaries independent.
            for phase, stamp in (("decoded", times[first]), ("update", last["updated_ns"]),
                                 ("ready", last["ready_ns"]), ("flush", last["finished_ns"])):
                results.setdefault(f"{stage}_{phase}", []).append(max(0, stamp - sent))
            # A burst is one PTY write. Keep all handler observations,
            # including the ones preceding the final shared repaint.
            if "event_updates_ns" in last:
                if resize_event is not None:
                    stamp = last["event_updates_ns"][resize_event]
                    record_event(results, stage, last, resize_event, sent)
                    results.setdefault(f"{stage}_reflow_lead", []).append(max(0, stamp - arrived))
                else:
                    for b in batches[first:end]:
                        for j in range(b["events"]):
                            record_event(results, stage, b, j, sent)
            phases = frame_phases(sent, batches[first:end])
            if "view" in phases:
                # _decoded already records this interval.
                del phases["dispatch"]
                for key, value in phases.items():
                    results.setdefault(f"{stage}_{key}", []).append(value)
        return results
