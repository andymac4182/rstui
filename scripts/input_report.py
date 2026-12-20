"""Print a compact input timing report from the raw bench-input CSV files."""

import argparse
import csv
from math import ceil
from pathlib import Path
from statistics import median

from input_stages import PRIOR_CAUSES, PRIOR_PHASES


def read_samples(path):
    samples = {}
    with path.open(newline="") as f:
        for row in csv.DictReader(f):
            times = samples.setdefault(row["workload"], [])
            if int(row["sample"]) != len(times) + 1 or int(row["latency_ns"]) < 0:
                raise ValueError(f"Invalid sample or sequence for {row['workload']}")
            times.append(int(row["latency_ns"]))
    return samples


def percentile_index(times):
    """Return the original index so every phase describes the very same input."""
    return sorted(range(len(times)), key=times.__getitem__)[ceil(len(times) * .99) - 1]


def prior_detail(samples, action, at):
    """Explain the preceding frame for a specific event, never a sum of percentiles."""
    keys = [action + "_event_prior_" + name for name in (*PRIOR_PHASES, *PRIOR_CAUSES)]
    if not any(key in samples for key in keys):
        return ""
    parts = [samples.get(key, []) for key in keys]
    busy = samples[action + "_event_busy"]
    if any(len(values) != len(busy) for values in parts):
        raise ValueError(f"Incomplete prior frame data for {action}")
    for delay, *values in zip(busy, *parts):
        phases, causes = values[:len(PRIOR_PHASES)], values[len(PRIOR_PHASES):]
        if (min(values) < 0 or sum(phases) != delay or sum(causes) != delay - phases[0]
                or sum(v > 0 for v in causes) > 1):
            raise ValueError(f"Inconsistent prior frame data for {action}")
    if not busy[at]:
        return ""
    cause = next((name for name, values in zip(PRIOR_CAUSES, parts[len(PRIOR_PHASES):])
                  if values[at]), "unobserved")
    fields = [f"{name} {values[at] / 1e3:.1f}" for name, values in zip(PRIOR_PHASES, parts)
              if values[at]]
    return f" Time overlapping prior work ({cause}) included " + ", ".join(fields) + " µs."


def event_tail(samples, action):
    """Follow one real event at p99, including a superseded move."""
    names = ("busy", "earlier", "pickup", "handle")
    keys = [action + "_event_" + name for name in names]
    if not any(k in samples for k in keys):
        return None
    phases = [samples.get(k, []) for k in keys]
    times = samples.get(action + "_event_update", [])
    if not times or any(len(part) != len(times) for part in phases):
        raise ValueError(f"Missing event phases for {action}")
    if any(sum(parts) != duration or min(parts) < 0 for duration, *parts in zip(times, *phases)):
        raise ValueError(f"Inconsistent event phases for {action}")
    at = percentile_index(times)
    busy, earlier, pickup, handle = (part[at] / 1e3 for part in phases)
    details = (f"{action} event {at + 1} reached p99 at {times[at]/1e3:.1f} µs. "
               f"Prior work {busy:.1f}, earlier input {earlier:.1f}, "
               f"pickup {pickup:.1f}, handler {handle:.1f} µs.")
    return times[at], details + prior_detail(samples, action, at)


def summary(samples):
    actions = [k for k in samples if k + "_update" in samples]
    if not actions:
        raise ValueError("No paired timings found. Record with --stages or --summary")
    lines = [
        "Microseconds from the PTY write. Each duration ends at the indicated stage.",
        f"{'Action':<25} {'Events':>7} {'Event p50':>10} {'p99':>10} {'Evt >1ms':>9} {'Batch p99':>10} "
        f"{'PTY n':>7} {'PTY p50':>10} {'p99':>10} {'PTY >1ms':>9}",
    ]
    if any(k.endswith("_submit") for k in samples):
        lines.insert(0, "Output thread on. Submit ends at handoff. PTY includes the matching output.")
    slow = []
    tails = []
    for action in actions:
        if tail := event_tail(samples, action):
            tails.append(tail)
        batch = samples[action + "_update"]
        observed = samples[action]
        events = samples.get(action + "_event_update")
        if not batch or len(batch) != len(observed):
            raise ValueError(f"Unpaired update and output for {action}")
        # A stream release is the last input. The 'latest' row includes
        # exactly the last report of each painted motion.
        if action.endswith(("_stream_latest", "_stream_drop")):
            events = batch
        at = percentile_index(batch)
        if events is None:
            event = f"{'-':>7} {'-':>10} {'-':>10} {'-':>9}"
        else:
            if not events or len(events) % len(batch):
                raise ValueError(f"Incomplete event times for {action}")
            tail = events[percentile_index(events)]
            late = sum(t > 1_000_000 for t in events)
            event = f"{len(events):7d} {median(events)/1e3:10.1f} {tail/1e3:10.1f} {late:9d}"
        output = observed[percentile_index(observed)]
        misses = sum(x > 1_000_000 for x in observed)
        lines.append(f"{action:<25} {event} {batch[at]/1e3:10.1f} "
                     f"{len(observed):7d} {median(observed)/1e3:10.1f} {output/1e3:10.1f} {misses:9d}")
        # A streamed batch can span different PTY writes. Its phase data
        # describe the first write for each paint, so don't pair those
        # phases with the latest report or with every individual event.
        if "_stream" not in action and action + "_busy" in samples:
            slow.append((batch[at], action, at))
    for action, values in samples.items():
        if action.endswith("_reflow_lead") and max(values, default=0):
            name = action.removesuffix("_reflow_lead")
            lines.append(f"{name} reflow reached the PTY before the resize handler finished "
                         f"on {sum(t > 0 for t in values)}/{len(values)} samples. "
                         f"Largest lead {max(values)/1e3:.1f} µs.")
    if slow:
        duration, action, at = max(slow)
        phases = [samples[action + k] for k in ("_busy", "_pickup", "_handle")]
        if not all(len(series) == len(samples[action]) for series in phases):
            raise ValueError(f"Unpaired phases for {action}")
        busy, pickup, handle = (series[at] for series in phases)
        rest = max(0, duration - busy - pickup - handle)
        lines.append(f"{action} sample {at + 1} had the highest discrete batch p99 at "
                     f"{duration/1e3:.1f} µs. Prior work {busy/1e3:.1f}, pickup {pickup/1e3:.1f}, "
                     f"handlers {handle/1e3:.1f}, other {rest/1e3:.1f} µs.")
    if tails:
        lines.append(max(tails)[1])
    return "\n".join(lines)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", type=Path, nargs="+")
    for source in parser.parse_args().files:
        print(source)
        print(summary(read_samples(source)))
