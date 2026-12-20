import csv
import time
from bisect import bisect_left


def monotonic_ns():
    """The exact same clock ID used by the Rust trace, including on macOS."""
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC)


class InputStages:
    """Match a PTY write and verified frame to every intervening Rust input batch."""

    def __init__(self, path):
        self.path = path
        self.steps = []

    def record(self, action, sent, arrived, reports=1):
        self.steps.append((action, sent, arrived, reports))

    def batches(self):
        with self.path.open(newline="") as trace:
            batches = [{key: int(value) for key, value in row.items()}
                       for row in csv.DictReader(trace)]
        times = [b["received_ns"] for b in batches]
        if times != sorted(times):
            raise RuntimeError("Input trace is out of order")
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
        return results
