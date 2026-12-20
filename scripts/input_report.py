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


EVENT_PHASES = ("busy", "earlier", "pickup", "handle")
LATE_FIELDS = (
    "trace", "output", "action", "event", "sample", "report_in_sample", "reports_in_sample",
    "previous_write_gap_us", "next_write_gap_us",
    "update_us", *(phase + "_us" for phase in EVENT_PHASES),
    "prior_cause", *("prior_" + phase + "_us" for phase in PRIOR_PHASES),
)


def late_rows(source, samples):
    """Index every late input after validation, including superseded motion."""
    output = output_mode(samples)
    for action, events, _, observed in action_times(samples):
        if not events or action.endswith("_stream_latest"):
            continue
        stride = len(events) // len(observed)
        prefix = action + "_event_"
        for index, duration in enumerate(events):
            if duration <= 1_000_000:
                continue
            sample, position = divmod(index, stride)
            row = dict(trace=source.name, output=output, action=action, event=index + 1,
                       sample=sample + 1, report_in_sample=position + 1,
                       reports_in_sample=stride, update_us=duration / 1e3)
            gaps = samples.get(action + "_write_gap")
            if action.endswith("_stream_drop"):
                moves = samples.get(action.removesuffix("_drop") + "_write_gap")
                if moves:
                    row["previous_write_gap_us"] = moves[-1] / 1e3
            elif gaps:
                # Continuous moves form a single sequence ending in a
                # release. Other gestures restart at each new sample.
                if action.endswith("_stream"):
                    if index:
                        row["previous_write_gap_us"] = gaps[index - 1] / 1e3
                    row["next_write_gap_us"] = gaps[index] / 1e3
                else:
                    offset = index - sample
                    if position:
                        row["previous_write_gap_us"] = gaps[offset - 1] / 1e3
                    if position + 1 < stride:
                        row["next_write_gap_us"] = gaps[offset] / 1e3
            # Older recordings may only have the total latency. A missing
            # phase is different from one measured at zero nanoseconds.
            for name in EVENT_PHASES:
                if series := samples.get(prefix + name):
                    row[name + "_us"] = series[index] / 1e3
            if prefix + "prior_older" in samples:
                prior = prefix + "prior_"
                for name in PRIOR_PHASES:
                    row["prior_" + name + "_us"] = samples[prior + name][index] / 1e3
                if row["busy_us"]:
                    row["prior_cause"] = next(
                        (c for c in PRIOR_CAUSES if samples[prior + c][index]), "unobserved")
            yield row


def output_mode(samples):
    if any(k.endswith("_submit") for k in samples):
        return "thread"
    if any(k.endswith("_flush") for k in samples):
        return "direct"
    return "unknown"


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
    keys = [action + "_event_" + name for name in EVENT_PHASES]
    if not any(k in samples for k in keys):
        if any(k.startswith(action + "_event_prior_") for k in samples):
            raise ValueError(f"Missing event phases for {action}")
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


def action_times(samples):
    """Pair all reports with their batch and matching terminal timings."""
    actions = [k for k in samples if k + "_update" in samples]
    if not actions:
        raise ValueError("No paired timings found. Record with --stages or --summary")
    for action in actions:
        batch = samples[action + "_update"]
        observed = samples[action]
        events = samples.get(action + "_event_update")
        if not batch or len(batch) != len(observed):
            raise ValueError(f"Unpaired update and output for {action}")
        # The last motion in a painted frame, or its release, is
        # also the last handler in that batch.
        if events is None and action.endswith(("_stream_latest", "_stream_drop")):
            events = batch
        if events is not None and (not events or len(events) % len(batch)):
            raise ValueError(f"Incomplete event times for {action}")
        gaps = samples.get(action + "_write_gap")
        if gaps is not None:
            expected = len(batch) if action.endswith("_stream") else len(events or ()) - len(batch)
            if len(gaps) != expected or not gaps or min(gaps) < 0:
                raise ValueError(f"Inconsistent write gaps for {action}")
        yield action, events, batch, observed


def distribution(values, prefix):
    names = ("samples", "p50_us", "p95_us", "p99_us", "max_us", "over_1ms")
    if values:
        ns = sorted(values)
        count = len(ns)
        values = (count, median(ns) / 1e3, ns[ceil(count * .95) - 1] / 1e3,
                  ns[ceil(count * .99) - 1] / 1e3, ns[-1] / 1e3,
                  sum(t > 1_000_000 for t in ns))
    else:
        values = [None] * len(names)
    return {f"{prefix}_{name}": value for name, value in zip(names, values)}


def csv_rows(source, samples):
    """Keep coalesced motions and their latest visible positions distinct."""
    output = output_mode(samples)
    for action, events, batch, observed in action_times(samples):
        row = dict(trace=source.name, output=output, action=action)
        row.update(distribution(events, "event"))
        row["batch_p99_us"] = batch[percentile_index(batch)] / 1e3
        row.update(distribution(observed, "pty"))
        # Keep every stage tied to the very same p99 input. The latest
        # motion in a frame can lack its own breakdown in older traces.
        at = percentile_index(events) if events is not None else None
        for phase in EVENT_PHASES:
            values = samples.get(f"{action}_event_{phase}")
            row[f"at_p99_{phase}_us"] = values[at] / 1e3 if values and at is not None else None
        yield row


def report_totals(rows):
    """Count each report once. Painted positions are a subset of the motion stream."""
    timed = [r for r in rows if r["event_samples"] and not r["action"].endswith("_stream_latest")]
    if not timed:
        return "No per-event timings in these traces."
    count = sum(r["event_samples"] for r in timed)
    late = sum(r["event_over_1ms"] for r in timed)
    tail = max(timed, key=lambda r: r["event_p99_us"])
    return (f"{count:,} input reports timed through handler completion. {late:,} took over 1 ms.\n"
            f"Highest action p99 {tail['event_p99_us']:,.1f} µs for {tail['action']} "
            f"({tail['output']}, {tail['trace']}, {tail['event_samples']:,} reports).")


def write_csv(destination, fields, rows):
    destination.parent.mkdir(parents=True, exist_ok=True)
    with destination.open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=fields, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def write_report(paths, destination, *, totals=False, late_csv=None):
    """Validate the full input set before writing either report."""
    paths = list(paths)
    outputs = [destination]
    if late_csv is not None:
        if (late_csv.resolve() == destination.resolve()
                or (late_csv.exists() and destination.exists() and destination.samefile(late_csv))):
            raise ValueError("Summary and late report destinations must differ")
        outputs.append(late_csv)
    for path in outputs:
        if path.exists() and any(path.samefile(source) for source in paths):
            raise ValueError("Report destination must differ from every raw trace")
    rows = []
    late = []
    for source in paths:
        samples = read_samples(source)
        summary(samples)  # includes the per-report and prior-frame consistency checks
        rows.extend(csv_rows(source, samples))
        if late_csv is not None:
            late.extend(late_rows(source, samples))
    if not rows:
        raise ValueError("No input traces")
    write_csv(destination, rows[0], rows)
    if late_csv is not None:
        write_csv(late_csv, LATE_FIELDS, late)
        if totals:
            print(f"Saved {late_csv} with {len(late):,} input reports over 1 ms")
    if totals:
        print(report_totals(rows))
    return len(rows)


def summary(samples):
    lines = [
        "Microseconds from the PTY write. Each duration ends at the indicated stage.",
        f"{'Action':<25} {'Events':>7} {'Event p50':>10} {'p99':>10} {'Evt >1ms':>9} {'Batch p99':>10} "
        f"{'PTY n':>7} {'PTY p50':>10} {'p99':>10} {'PTY >1ms':>9}",
    ]
    if any(k.endswith("_submit") for k in samples):
        lines.insert(0, "Output thread on. Submit ends at handoff. PTY includes the matching output.")
    slow = []
    tails = []
    for action, events, batch, observed in action_times(samples):
        if tail := event_tail(samples, action):
            tails.append(tail)
        at = percentile_index(batch)
        if events is None:
            event = f"{'-':>7} {'-':>10} {'-':>10} {'-':>9}"
        else:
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
    parser.add_argument("--csv", type=Path, help="save one validated row per action and trace")
    parser.add_argument("--late-csv", type=Path, help="with --csv, index every input over 1 ms")
    args = parser.parse_args()
    if args.late_csv and not args.csv:
        parser.error("--late-csv requires --csv")
    if args.csv:
        count = write_report(args.files, args.csv, totals=True, late_csv=args.late_csv)
        print(f"Saved {args.csv} with {count:,} action rows")
    else:
        for source in args.files:
            print(source)
            print(summary(read_samples(source)))
