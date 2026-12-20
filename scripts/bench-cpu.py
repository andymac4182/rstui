#!/usr/bin/env python3
"""Measure headless or full-screen terminal CPU counters on macOS using proc_pid_rusage."""

import argparse
import csv
import json
import os
from pathlib import Path
import runpy
import statistics
import subprocess
import sys

from mac_cpu import counters
from bench_grid import add_size_option, grids as selected_grids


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
        batched = binary.name.startswith("input_cpu") or mode[0].startswith(("--query-", "--window-", "--send-"))
        expected = b"1000 batches in " if batched else b"1000 frames in "
        if binary.name.startswith("pointer"):
            expected = b"1000 transfers in "
        if process.returncode or not output.startswith(expected):
            raise RuntimeError(f"Playback failed for {binary}")
        sample = [(end - start) / 1000 for start, end in zip(*readings)]
        if min(sample) <= 0:
            raise RuntimeError("Instruction or cycle counters unavailable")
        return sample


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--bin-dir", type=Path, help="use already built release examples")
    add_size_option(parser)
    parser.add_argument("--basic", action="store_true", help="skip --hot, --split, --pin and --pin-hot for older comparison builds")
    suite = parser.add_mutually_exclusive_group()
    suite.add_argument("--delivery", action="store_true", help="compare sending 512 messages individually and in groups of 16")
    suite.add_argument("--input", action="store_true", help="count keyboard dispatch, input history, form edits and request completion without drawing")
    suite.add_argument("--windows", action="store_true", help="compare ordered table windows with full scans")
    suite.add_argument("--queries", action="store_true", help="measure cache reads, evictions and live graph updates")
    suite.add_argument("--column-moves", action="store_true", help="compare two ways of moving columns across 100,000 rows")
    suite.add_argument("--pointer", action="store_true", help="measure a complete Kanban card transfer at 400x120")
    suite.add_argument("--gestures", nargs="*", metavar="NAME",
                       choices=("column","divider","drawer","day","week","month","agenda"),
                       help="measure grid, drawer and calendar drags at 400x120, optionally filtering by name")
    suite.add_argument("--network", action="store_true", help="measure moving dependency graphs with and without Voronoi regions")
    suite.add_argument("--telemetry", action="store_true", help="measure ingestion, live sampling and the linked plot/table")
    suite.add_argument("--source", action="store_true", help="count full editor, highlighted code and A2UI preview draws")
    suite.add_argument("--strips", action="store_true", help="count sparkline, stat panel, tab strip, agenda, radar and dot plot instructions including buffer reset")
    suite.add_argument("--plots", action="store_true", help="count layered plot instructions including buffer reset")
    suite.add_argument("--tables", action="store_true", help="count virtual tables and 10,000-row queries including redraw")
    suite.add_argument("--calendar", action="store_true", help="count day, week and month drawing instructions including buffer reset")
    suite.add_argument("--pixels", action="store_true", help="count sparse and dense Canvas layers, scatter and Sankey drawing")
    suite.add_argument("--shapes", action="store_true", help="count funnel, bar, histogram, heatmap, waterfall, violin and scatter drawing")
    suite.add_argument("--charts", action="store_true", help="count chart drawing instructions including buffer reset")
    suite.add_argument("--text", action="store_true", help="measure text rows, labels, word wrap and indexed log jumps")
    suite.add_argument("--documents", action="store_true", help="compare prepared and opaque Markdown and diff scrolling")
    suite.add_argument("--draw", action="store_true", help="compare sparse and dense draws with memory and ANSI backends")
    parser.add_argument("--terminal", action="store_true",
                        help="include input polling, ANSI encoding and pseudo-terminal writes")
    parser.add_argument("--csv", type=Path, help="write each sample to this CSV file")
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1:
        parser.error("requires macOS and a positive run count")
    batched = args.input or args.queries or args.windows or args.delivery
    transfer = args.pointer or args.gestures is not None or args.column_moves
    specialized = any((batched, transfer, args.documents, args.source, args.strips, args.text, args.telemetry, args.network,
                       args.plots, args.tables, args.calendar, args.draw, args.charts, args.shapes, args.pixels))
    if specialized and (args.basic or args.terminal):
        parser.error("use --basic and --terminal only with the default playback suite")
    try:
        grids = [f"{w}x{h}" for w, h in selected_grids(args.size)]
    except ValueError as err:
        parser.error(str(err))
    targets = ["-p", "rstui-bench", "--example", "chart_cpu"] if (args.pixels or args.shapes or args.charts or args.calendar or args.tables or args.plots or args.strips) else [
        "-p", "rstui-kitchen-sink", "--examples"]
    if args.draw or args.text or args.source or args.documents:
        targets = ["-p", "rstui-kitchen-sink", "--example", "draw_cpu"]
    if args.telemetry or args.network or args.queries or args.windows:
        targets = ["-p", "rstui", "--bench", "apps"]
    if transfer:
        if grids != ["400x120"]:
            parser.error("the pointer replay uses a fixed 400x120 grid")
        targets = ["-p", "rstui-kitchen-sink", "--bench", "pointer"]
    if batched or args.column_moves:
        grids = ["n/a"]
    if args.input:
        targets = ["-p", "rstui-devtools", "--features", "keymap,ai", "--example", "input_cpu"]
    if args.delivery:
        targets = ["-p", "rstui", "--features", "async", "--test", "inbox_cost"]
    if args.bin_dir:
        binaries = {name: args.bin_dir / name for name in ("chat", "frame_rate", "chart_cpu", "draw_cpu", "apps", "input_cpu", "pointer", "inbox_cost")}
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
        heading = "Input batches" if args.input else "Query batches"
        if args.windows:
            heading = "Date filters"
        if args.delivery:
            heading = "Bounded delivery, 512 messages per batch"
        print(heading if batched else f"Grid {grid}", flush=True)
        workloads = [("chat", ["--bench"]), ("frame_rate", ["--headless"])]
        if not args.basic:
            workloads.append(("chat", ["--bench", "--hot"]))
        if not specialized and not args.basic and int(grid.split("x")[0]) >= 180:
            workloads.append(("chat", ["--bench", "--split"]))
            workloads.append(("chat", ["--bench", "--pin"]))
            workloads.append(("chat", ["--bench", "--pin-hot"]))
        if args.column_moves:
            workloads = [("pointer", [mode]) for mode in ("--move-headers", "--move-cells")]
        if args.gestures is not None:
            motions = args.gestures or ("column", "divider", "drawer", "day", "week", "month", "agenda")
            workloads = [("pointer", ["--" + backend, "--gestures", motion])
                         for motion in motions for backend in ("memory", "xterm")]
        if args.pointer:
            workloads = [("pointer", ["--" + stage]) for stage in ("memory", "ansi", "xterm")]
        if args.network:
            workloads = [("apps", ["--network-" + stage]) for stage in ("nodes", "regions")]
        if args.telemetry:
            workloads = [("apps", ["--cpu-" + stage]) for stage in ("ingest", "sample", "live")]
        if args.documents:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("manual", "manual-window", "patch", "patch-window")]
        if args.source:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("editor", "jump", "syntax", "code", "a2ui")]
        if args.strips:
            workloads = [("chart_cpu", [case]) for case in ("spark", "stats", "tabs", "agenda", "radar", "cloud")]
        if args.plots:
            workloads = [("chart_cpu", [case]) for case in ("area", "ribbon", "overlay", "mesh", "bins", "sunburst")]
        if args.tables:
            workloads = [("chart_cpu", [case]) for case in (
                "table", "sheet", "narrow", "labels",
                "project-filter", "project-group", "project-sort", "project-cache", "project-regroup", "project-reverse", "project-indexed",
            )]
        if args.calendar:
            workloads = [("chart_cpu", [case]) for case in ("day", "week", "month", "overlaps", "bookings", "trips")]
        if args.pixels:
            workloads = [("chart_cpu", [case]) for case in ("layered", "solid", "scatter", "sankey", "pixels", "rows", "mono_dense", "mixed_dense", "mono_layers")]
        if args.shapes:
            workloads = [("chart_cpu", [case]) for case in ("funnel", "bars", "bars_h", "stacked", "stacked_h",
                          "grouped", "grouped_h", "waterfall", "waterfall_h",
                          "histogram", "heat", "heat_rgb", "heat_float", "heat_wide",
                          "violin", "violin_h", "scatter")]
        if args.charts:
            workloads = [("chart_cpu", [case]) for case in
                         ("bullet", "vertical", "pie", "donut", "sankey", "sparse_flow", "treemap",
                          "background", "paired", "stripe")]
        if args.draw:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("field", "frame", "dense", "wash", "flip", "stripe", "drawer", "modal", "popup", "event", "content", "shimmer", "loading", "ring", "keymap", "help")]
            workloads.append(("draw_cpu", ["snapshot"]))
        if args.text:
            workloads = [("draw_cpu", [pattern, *flags]) for flags in ([], ["--ansi"])
                         for pattern in ("paragraph", "labels", "wrapped", "log")]
        if args.input:
            inputs = ("quit", "arrow", "unbound", "sequence", "inactive", "reply",
                      "groups", "edits", "submit", "record", "inspect")
            workloads = [("input_cpu", [case]) for case in inputs]
        if args.queries:
            stages = ("read", "fixed", "watch", "hit", "active", "focus", "replace",
                      "leaf", "branch", "switch", "all")
            workloads = [("apps", ["--query-" + stage]) for stage in stages]
        if args.windows:
            workloads = [("apps", ["--window-" + stage]) for stage in ("scan", "ordered", "billion")]
        if args.delivery:
            workloads = [("inbox_cost", ["--send-single"]), ("inbox_cost", ["--send-grouped"])]
        unit = "transfer" if transfer else "batch" if batched else "frame"
        for name, flags in workloads:
            label = " ".join(flags if specialized else [name, *flags[1:]])
            if args.gestures is not None:
                label = flags[2] + "-" + flags[0].removeprefix("--")
            if args.pointer or args.column_moves:
                label = flags[0].removeprefix("--")
            if args.telemetry or args.network or args.queries or args.windows or args.delivery:
                label = flags[0].split("-", 3)[-1]
            results = [measure(binaries[name], flags, grid) for _ in range(args.runs)]
            for index, result in enumerate(results, 1):
                records.append([grid, label, index, 1000, *result])
            instructions, cycles = map(statistics.median, zip(*results))
            print(f"{label}  {instructions:,.0f} instructions/{unit}  {cycles:,.0f} cycles/{unit}", flush=True)
    if args.csv:
        args.csv.parent.mkdir(parents=True, exist_ok=True)
        with args.csv.open("w", newline="") as output:
            writer = csv.writer(output)
            samples = "transfers" if transfer else "batches" if batched else "frames"
            writer.writerow(["grid", "workload", "trial", samples, f"instructions_per_{unit}", f"cycles_per_{unit}"])
            writer.writerows(records)


if __name__ == "__main__":
    main()
