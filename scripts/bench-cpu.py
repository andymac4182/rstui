#!/usr/bin/env python3
"""Measure headless or full-screen terminal CPU counters on macOS using proc_pid_rusage."""

import argparse
import csv
import ctypes
import json
import re
import os
from pathlib import Path
import runpy
import statistics
import subprocess
import sys


def counters(pid):
    # Darwin sys/resource.h, struct rusage_info_v4. A 16-byte UUID and
    # 29 uint64_t fields precede ri_instructions and ri_cycles.
    lib = ctypes.CDLL(None, use_errno=True)
    info = (ctypes.c_uint64 * 37)()
    if lib.proc_pid_rusage(pid, 4, ctypes.byref(info)):
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err))
    return info[31], info[32]


def trial(binary, mode, grid):
    env = dict(os.environ, RSTUI_BENCH_CPU="1", RSTUI_BENCH_SIZE=grid)
    with subprocess.Popen([binary, *mode], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as process:
        readings = []
        for marker in (b"cpu start", b"cpu finish"):
            if process.stdout.readline().strip() != marker:
                raise RuntimeError(f"Missing {marker!r} from {binary}")
            readings.append(counters(process.pid))
            process.stdin.write(b"\n")
            process.stdin.flush()
        output, _ = process.communicate(timeout=30)
        if process.returncode or not output.startswith(b"1000 frames in "):
            raise RuntimeError(f"Playback failed for {binary}")
        sample = [(end - start) / 1000 for start, end in zip(*readings)]
        if min(sample) <= 0:
            raise RuntimeError("Instruction or cycle counters unavailable")
        return sample


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--bin-dir", type=Path, help="use already built release examples")
    parser.add_argument("--size", action="append", help="COLSxROWS. Repeat for multiple grids.")
    parser.add_argument("--basic", action="store_true", help="skip --hot and --split for older comparison builds")
    parser.add_argument("--telemetry", action="store_true", help="measure ingestion, live sampling and the linked plot/table")
    parser.add_argument("--source", action="store_true", help="count full editor, highlighted code and A2UI preview draws")
    parser.add_argument("--strips", action="store_true", help="count sparkline, stat panel, tab strip, agenda, radar and dot plot instructions including buffer reset")
    parser.add_argument("--plots", action="store_true", help="count layered plot instructions including buffer reset")
    parser.add_argument("--tables", action="store_true", help="count virtual table instructions including buffer reset")
    parser.add_argument("--calendar", action="store_true", help="count day, week and month drawing instructions including buffer reset")
    parser.add_argument("--charts", action="store_true", help="count chart drawing instructions including buffer reset")
    parser.add_argument("--text", action="store_true", help="measure text rows, labels, word wrap and indexed log jumps")
    parser.add_argument("--draw", action="store_true", help="compare sparse and dense draws with memory and ANSI backends")
    parser.add_argument("--terminal", action="store_true",
                        help="include input polling, ANSI encoding and pseudo-terminal writes")
    parser.add_argument("--csv", type=Path, help="write each sample to this CSV file")
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1:
        parser.error("requires macOS and a positive run count")
    if args.source and (args.strips or args.text or args.telemetry or args.plots or args.tables or args.calendar or args.draw or args.charts or args.basic or args.terminal):
        parser.error("--source runs standalone")
    if args.strips and (args.text or args.telemetry or args.plots or args.tables or args.calendar or args.draw or args.charts or args.basic or args.terminal):
        parser.error("--strips runs standalone")
    if args.text and (args.telemetry or args.plots or args.tables or args.calendar or args.draw or args.charts or args.basic or args.terminal):
        parser.error("--text runs standalone")
    if args.telemetry and (args.plots or args.tables or args.calendar or args.draw or args.charts or args.basic or args.terminal):
        parser.error("--telemetry runs standalone")
    if args.plots and (args.tables or args.calendar or args.draw or args.charts or args.basic or args.terminal):
        parser.error("--plots runs standalone")
    if args.tables and (args.calendar or args.draw or args.charts or args.basic or args.terminal):
        parser.error("--tables runs standalone")
    if args.calendar and (args.draw or args.charts or args.basic or args.terminal):
        parser.error("--calendar runs standalone")
    if args.draw and (args.charts or args.basic or args.terminal):
        parser.error("--draw runs standalone")
    if args.charts and (args.basic or args.terminal):
        parser.error("--charts requires headless mode without --basic")
    grids = args.size or [os.getenv("RSTUI_BENCH_SIZE", "284x92")]
    for grid in grids:
        if not re.fullmatch(r"[0-9]{1,5}x[0-9]{1,5}", grid):
            parser.error("supply a COLSxROWS grid")
        cols, rows = map(int, grid.split("x"))
        if not (80 <= cols < 65535 and 24 <= rows < 65535 and cols * rows <= 1000000):
            parser.error("select a terminal grid of at least 80x24 and at most one million cells")
    targets = ["-p", "rstui-bench", "--example", "chart_cpu"] if (args.charts or args.calendar or args.tables or args.plots or args.strips) else [
        "-p", "rstui-kitchen-sink", "--examples"]
    if args.draw or args.text or args.source:
        targets = ["-p", "rstui-kitchen-sink", "--example", "draw_cpu"]
    if args.telemetry:
        targets = ["-p", "rstui", "--bench", "apps"]
    if args.bin_dir:
        binaries = {name: args.bin_dir / name for name in ("chat", "frame_rate", "chart_cpu", "draw_cpu", "apps")}
    else:
        build = subprocess.check_output(
            ["cargo", "build", "--release", *targets, "--message-format=json-render-diagnostics"],
            cwd=Path(__file__).resolve().parent.parent, text=True,
        )
        binaries = {obj["target"]["name"]: Path(obj["executable"])
                    for obj in map(json.loads, build.splitlines()) if obj.get("executable")}
    if args.terminal:
        pty_trial = runpy.run_path(str(Path(__file__).with_name("bench-pty.py")))["trial"]

        def measure(binary, flags, grid):
            cols, rows = map(int, grid.split("x"))
            return pty_trial(binary, ["--unpaced", *flags[1:]], cols, rows, counters=counters)
    else:
        measure = trial
    records = []
    for grid in grids:
        print(f"Grid {grid}", flush=True)
        workloads = [("chat", ["--bench"]), ("frame_rate", ["--headless"])]
        if not args.basic:
            workloads.append(("chat", ["--bench", "--hot"]))
        if not args.basic and int(grid.split("x")[0]) >= 180:
            workloads.append(("chat", ["--bench", "--split"]))
        if args.telemetry:
            workloads = [("apps", ["--cpu-" + stage]) for stage in ("ingest", "sample", "live")]
        if args.source:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("editor", "jump", "syntax", "code", "a2ui")]
        if args.strips:
            workloads = [("chart_cpu", [case]) for case in ("spark", "stats", "tabs", "agenda", "radar", "cloud")]
        if args.plots:
            workloads = [("chart_cpu", [case]) for case in ("area", "ribbon", "overlay", "mesh", "bins", "sunburst")]
        if args.tables:
            workloads = [("chart_cpu", [case]) for case in ("table", "sheet", "narrow", "labels")]
        if args.calendar:
            workloads = [("chart_cpu", [case]) for case in ("day", "week", "month", "overlaps", "bookings", "trips")]
        if args.charts:
            workloads = [("chart_cpu", [case]) for case in
                         ("bullet", "vertical", "pie", "donut", "sankey")]
        if args.draw:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("field", "frame", "dense", "drawer", "modal", "keymap", "help")]
            workloads.append(("draw_cpu", ["snapshot"]))
        if args.text:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("paragraph", "labels", "wrapped", "log")]
        for name, flags in workloads:
            label = " ".join(flags if args.charts or args.text or args.draw or args.calendar or args.tables or args.plots or args.strips or args.source else [name, *flags[1:]])
            if args.telemetry:
                label = flags[0].removeprefix("--cpu-")
            results = [measure(binaries[name], flags, grid) for _ in range(args.runs)]
            for index, result in enumerate(results, 1):
                records.append([grid, label, index, 1000, *result])
            instructions, cycles = map(statistics.median, zip(*results))
            print(f"{label}  {instructions:,.0f} instructions/frame  {cycles:,.0f} cycles/frame", flush=True)
    if args.csv:
        with args.csv.open("w", newline="") as output:
            writer = csv.writer(output)
            writer.writerow(["grid", "workload", "trial", "frames", "instructions_per_frame", "cycles_per_frame"])
            writer.writerows(records)


if __name__ == "__main__":
    main()
