"""Measure the very first gesture in independent 400×120 terminal sessions."""

from statistics import median

from input_report import percentile_index
from input_stages import InputStages


def first_drags(name, folder, args, play, launches):
    """Keep startup and resource costs separate from time after a PTY write."""
    results = {}
    trials = []
    for n in range(1, args.count + 1):
        stages = InputStages(folder / f"{name}-{n}.csv", check_allocations=args.check_allocations,
                             check_events=True, async_runtime=args.async_runtime, inbox=args.inbox)
        launch = dict(gesture=name, sample=n, observe_ms=args.observe_ms)
        samples = play(stages, launch)
        samples.update(stages.totals())
        if launch.get("first_frame_ns", 0) <= 0:
            raise RuntimeError(f"{name} missing first frame time for process {n}")
        if launch.get("first_input_ns", 0) < launch["first_frame_ns"]:
            raise RuntimeError(f"{name} missing first input after startup for process {n}")
        if args.check_allocations:
            if not stages.checked_reports:
                raise RuntimeError(f"No checked reports for process {n}")
            launch["checked_reports"] = stages.checked_reports
        if args.inbox:
            launch["delivery"] = stages.deliveries()
        if not samples or (results and samples.keys() != results.keys()):
            raise RuntimeError(f"Incomplete first {name} drag in process {n}")
        for stage, values in samples.items():
            results.setdefault(stage, []).extend(values)
        trials.append(launch)

    starts = [r["first_frame_ns"] for r in trials]
    gaps = [r["first_input_ns"] - r["first_frame_ns"] for r in trials]
    memory = [r["max_rss_bytes"] for r in trials if "max_rss_bytes" in r]
    detail = (f", median peak RSS {median(memory) / 2**20:.2f} MiB" if memory else "")
    print(f"{name} first frame in {len(starts)} fresh processes, "
          f"median {median(starts) / 1e6:.2f} ms, p99 {starts[percentile_index(starts)] / 1e6:.2f} ms{detail}")
    print(f"Median delay in the driver before first input {median(gaps) / 1e6:.2f} ms")
    if args.check_allocations:
        reports = sum(t["checked_reports"] for t in trials)
        print(f"{reports:,} input reports checked, 0 heap calls during input")
    launches.extend(trials)
    return {"first_" + action: times for action, times in results.items()}
