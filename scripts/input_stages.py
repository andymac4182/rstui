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


def parse_batch(row):
    stamps = row.pop("event_updates_ns", None)
    batch = {key: int(value) for key, value in row.items()}
    if stamps is not None:
        try:
            values = [int(stamp) for stamp in stamps.split()]
        except ValueError as exc:
            raise RuntimeError(f"Invalid handler time at frame {batch['frame']}") from exc
        if (not values or len(values) != batch["events"] or values != sorted(values)
                or values[0] < batch["received_ns"] or values[-1] != batch["updated_ns"]):
            raise RuntimeError(f"Invalid handler times at frame {batch['frame']}")
        batch["event_updates_ns"] = values
    return batch


class InputStages:
    """Match a PTY write and verified frame to every intervening Rust input batch."""

    def __init__(self, path, *, check_allocations=False, check_events=False):
        self.path = path
        self.steps = []
        self.check_allocations = check_allocations
        self.check_events = check_events
        self.checked_batches = 0
        self.checked_reports = 0
        self.last_frame = -1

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

    def record(self, action, sent, arrived, reports=1):
        self.steps.append((action, sent, arrived, reports))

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
        for stage, sent, arrived, reports in self.steps:
            i = bisect_left(times, sent - resolution - 1000, lo=end)
            first = i
            while reports > 0:
                if i == len(batches) or times[i] > arrived + resolution + 1000:
                    raise RuntimeError(f"Missing {stage} input batch")
                b = batches[i]
                if (not 0 < b["events"] <= reports or b["bracket_ns"] > 2000
                        or not b["received_ns"] <= b["updated_ns"] <= b["ready_ns"] <= b["finished_ns"]):
                    raise RuntimeError(f"Invalid timing or report count for {stage} at frame {b['frame']}")
                reports -= b["events"]
                i += 1
            end = i
            last = batches[end - 1]
            if not last["produced"] or last["ready_ns"] > arrived + resolution + 1000:
                raise RuntimeError(f"Missing {stage} update before verified screen change")
            # A writer can return from flush after the PTY read completes.
            # Keep those two boundaries independent.
            for phase, stamp in (("decoded", times[first]), ("update", last["updated_ns"]),
                                 ("ready", last["ready_ns"]), ("flush", last["finished_ns"])):
                results.setdefault(f"{stage}_{phase}", []).append(max(0, stamp - sent))
            # A burst is one PTY write. Keep all handler observations,
            # including the ones preceding the final shared repaint.
            if "event_updates_ns" in last:
                timings = results.setdefault(f"{stage}_event_update", [])
                for b in batches[first:end]:
                    timings.extend(max(0, t - sent) for t in b["event_updates_ns"])
            phases = frame_phases(sent, batches[first:end])
            if "view" in phases:
                # _decoded already records this interval.
                del phases["dispatch"]
                for key, value in phases.items():
                    results.setdefault(f"{stage}_{key}", []).append(value)
        return results
