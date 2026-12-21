#!/usr/bin/env python3
"""Compare repeated bench-input runs, pooling raw samples and retaining each run's p99."""

import argparse
from pathlib import Path

from input_report import (action_times, distribution, output_mode, percentile_index,
                          read_samples, report_totals, summary, write_csv)


def combine(runs, kind):
    # Each run contributes all reports. A short stall may exceed the
    # budget in one run while leaving the pooled p99 below it.
    peaks = [values[percentile_index(values)] for values in runs]
    combined = [value for values in runs for value in values]
    result = distribution(combined, kind)
    worst = max(peaks)
    rank = (999 * len(combined) + 999) // 1000
    result.update({
        kind + "_p999_us": sorted(combined)[rank - 1] / 1e3,
        kind + "_worst_run": peaks.index(worst) + 1,
        kind + "_worst_p99_us": worst / 1e3,
        kind + "_runs_over_1ms_p99": sum(t > 1_000_000 for t in peaks),
    })
    return result


def compare_trace(paths):
    """Read one set of like-for-like replays, dropping unused per-phase arrays between files."""
    expected_mode = None
    runs = []
    for path in paths:
        samples = read_samples(path)
        summary(samples)  # Validate the phases of every report before pooling.
        mode = output_mode(samples)
        if expected_mode is not None and mode != expected_mode:
            raise ValueError(f"Different output writers in {path}")
        expected_mode = mode
        actions = {}
        for action, events, batch, observed in action_times(samples):
            if not events:
                raise ValueError(f"Missing per-event data for {action} in {path}")
            values = (events, batch, observed)
            # The number of distinct frames painted can vary for the same
            # number of moves. Keep these rows separate from the complete stream.
            if runs and action in runs[0] and not action.endswith("_stream_latest"):
                if list(map(len, values)) != list(map(len, runs[0][action])):
                    raise ValueError(f"Different sample counts for {action} in {path}")
            actions[action] = values
        if runs and actions.keys() != runs[0].keys():
            raise ValueError(f"Different actions in {path}")
        runs.append(actions)
        del samples
    for action in runs[0]:
        row = dict(trace=paths[0].name, output=expected_mode, action=action, runs=len(runs))
        for i, kind in enumerate(("event", "batch", "pty")):
            row.update(combine([run[action][i] for run in runs], kind))
        yield row


def compare(directories, destination, traces=()):
    """Require the same recordings in every run. Never silently intersect partial suites."""
    if len(directories) < 2:
        raise ValueError("Provide at least two run directories")
    if any(destination.resolve().parent == d.resolve() for d in directories):
        raise ValueError("Save the comparison outside the input directories")
    names = set(traces)
    if names:
        if any(Path(n).name != n or not n.endswith(".csv") for n in names):
            raise ValueError("Use trace filenames ending in .csv")
    else:
        names = {p.name for p in directories[0].glob("*.csv")}
        for directory in directories[1:]:
            if names != {p.name for p in directory.glob("*.csv")}:
                raise ValueError(f"Different trace sets in {directory}")
    if not names:
        raise ValueError("No traces found")
    if destination.exists() and any(destination.samefile(p) for d in directories for p in d.glob("*.csv")):
        raise ValueError("Destination must differ from the input traces")
    seen = set()
    rows = []
    for name in sorted(names):
        paths = [d / name for d in directories]
        for path in paths:
            meta = path.stat()
            identity = meta.st_dev, meta.st_ino
            if identity in seen:
                raise ValueError(f"Duplicate input trace {path}")
            seen.add(identity)
        rows.extend(compare_trace(paths))
    write_csv(destination, rows[0], rows)
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directories", type=Path, nargs="+", help="raw trace directories in run order")
    parser.add_argument("--csv", type=Path, required=True, help="save the comparison outside those directories")
    parser.add_argument("--trace", action="append", default=[], help="restrict to this filename (repeatable)")
    args = parser.parse_args()
    try:
        rows = compare(args.directories, args.csv, args.trace)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"Pooled {len(args.directories)} runs. Run numbers start at 1 in argument order.")
    print(report_totals(rows))
    worst = max(rows, key=lambda r: r["event_worst_p99_us"])
    print(f"Highest single-run event p99 {worst['event_worst_p99_us']:,.1f} µs for "
          f"{worst['action']} in {worst['trace']} (run {worst['event_worst_run']}).")
    print(f"Saved {args.csv} with {len(rows):,} rows")
