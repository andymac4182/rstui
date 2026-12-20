#!/usr/bin/env python3
"""Measure full-screen output to a draining POSIX pseudo-terminal."""

import argparse
import csv
import errno
import fcntl
import json
import math
import os
from pathlib import Path
import pty
import re
import select
import signal
import statistics
import struct
import subprocess
import termios
import time

from bench_grid import add_size_option, grids as selected_grids


ROOT = Path(__file__).resolve().parent.parent


def parse_summary(name, summary):
    match = re.search(rb"1000 frames in [\d.]+s, ([\d.]+) fps, (\d+) allocation calls, (\d+) bytes, "
                      rb"p99 work [^,\r\n]+, (\d+) reallocations, (\d+) deallocations", summary)
    if not match:
        raise RuntimeError(f"{name}: missing frame or heap counters")
    fps, calls, size, resizes, frees = match.groups()
    if any(map(int, (calls, size, resizes, frees))):
        raise RuntimeError(f"{name}: steady-state heap activity in {match[0]!r}")
    return float(fps), int(calls), int(size), int(resizes), int(frees)


def trial(binary, flags, cols, rows, *, verify_scroll=None, counters=None):
    # A separate stderr pipe carries two single-byte checkpoints. The child
    # only waits for an acknowledgment in terminal CPU measurement mode.
    if counters is not None:
        control, sender = os.pipe()
    pid, fd = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            os.environ.pop("NO_COLOR", None)
            os.environ.pop("RSTUI_BENCH_PTY_CPU", None)
            if counters is not None:
                os.dup2(sender, 2)
                os.environ["RSTUI_BENCH_PTY_CPU"] = "1"
            os.environ.update(TERM="xterm-256color", COLORTERM="truecolor")
            if verify_scroll is False:
                os.environ["RSTUI_NO_SCROLL"] = "1"
                os.environ.pop("RSTUI_REPEAT", None)
            elif verify_scroll is True:
                os.environ.pop("RSTUI_NO_SCROLL", None)
            os.execv(binary, [str(binary), *flags])
        finally:
            os._exit(127)

    data = bytearray()
    readings = []
    watch = [fd]
    if counters is not None:
        os.close(sender)
        watch.append(control)
    deadline = time.monotonic() + 30
    try:
        while True:
            remaining = deadline - time.monotonic()
            ready = select.select(watch, [], [], max(0, remaining))[0]
            if not ready or remaining <= 0:
                raise TimeoutError(f"{binary.name} exceeded 30 seconds")
            if counters is not None and control in ready:
                marker = os.read(control, 256)
                if marker != (b"F" if readings else b"S"):
                    raise RuntimeError(f"{binary.name}: unexpected checkpoint {marker!r}")
                readings.append(counters(pid))
                os.write(fd, marker)
                if len(readings) == 2:
                    watch.remove(control)
            if fd not in ready:
                continue
            try:
                chunk = os.read(fd, 65536)
            except OSError as err:
                if err.errno == errno.EIO:  # Linux PTY closes after the last writer.
                    break
                raise
            if not chunk:
                break
            data.extend(chunk)
    except BaseException:
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        raise
    finally:
        if counters is not None:
            os.close(control)
        os.close(fd)
        _, status = os.waitpid(pid, 0)

    # The initial draw and 100 warmup frames precede the 1,000 samples.
    output, _, summary = data.rpartition(b"\x1b[?1049l")
    updates = output.count(b"\x1b[?2026h")
    if (status or updates != 1101 or output.count(b"\x1b[?2026l") != updates
            or b"38;2;" not in output):
        raise RuntimeError(f"{binary.name}: incomplete playback ({status=}, {updates=})")
    fps, calls, size, resizes, frees = parse_summary(binary.name, summary)
    print(f"  {fps:8.1f} fps   {calls} allocations   {size} allocated bytes"
          f"   {resizes} resizes   {frees} frees   {len(output):,} terminal bytes")
    if counters is not None:
        if len(readings) != 2:
            raise RuntimeError(f"{binary.name}: missing terminal CPU checkpoints")
        sample = [(end - start) / 1000 for start, end in zip(*readings)]
        if min(sample) <= 0:
            raise RuntimeError("Instruction or cycle counters unavailable")
        return sample
    if verify_scroll is not None:
        return output
    return fps, calls, size, len(output), resizes, frees


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    add_size_option(parser)
    parser.add_argument("--csv", type=Path, help="write all measured runs to this CSV file")
    parser.add_argument("--paced", action="store_true", help="also measure the 1 ms timer")
    parser.add_argument("--verify-screen", action="store_true",
                        help="compare each frame and style with scroll regions disabled in a separate run")
    repeat = parser.add_mutually_exclusive_group()
    repeat.add_argument("--repeat-chars", action="store_const", const="1",
                        help="model support for repeating ASCII with CSI Ps b (REP)")
    repeat.add_argument("--repeat-graphics", action="store_const", const="graphics", dest="repeat_chars",
                        help="also repeat box-drawing and block characters with REP")
    parser.add_argument("--column-scroll", action="store_true",
                        help="model explicit DEC left/right margin support in the PTY")
    parser.add_argument("--only", choices=("chat", "frame_rate"), help="restrict to one example")
    parser.add_argument("--min-fps", type=float, help="fail if any unpaced median is below the threshold")
    args = parser.parse_args()
    if args.repeat_chars:
        os.environ["RSTUI_REPEAT"] = args.repeat_chars
        os.environ.pop("RSTUI_NO_SCROLL", None)
    else:
        os.environ.pop("RSTUI_REPEAT", None)
    if args.column_scroll:
        os.environ["RSTUI_COLUMN_SCROLL"] = "1"
        os.environ.pop("RSTUI_NO_SCROLL", None)
    if args.min_fps is not None and (not math.isfinite(args.min_fps) or args.min_fps <= 0):
        parser.error("--min-fps must be positive and finite")
    if args.runs < 1:
        parser.error("--runs must be positive")
    try:
        grids = selected_grids(args.size)
    except ValueError as err:
        parser.error(str(err))
    # Ask Cargo for the executable paths, including custom target directories.
    build = subprocess.check_output(
        ["cargo", "build", "--release", "-p", "rstui-kitchen-sink",
         "--examples", "--message-format=json-render-diagnostics"],
        cwd=ROOT, text=True,
    )
    binaries = {obj["target"]["name"]: Path(obj["executable"])
                for obj in map(json.loads, build.splitlines()) if obj.get("executable")}
    failures = []
    records = []
    for cols, rows in grids:
        print(f"Grid {cols}×{rows} ({cols * rows:,} cells)")
        measure(args, binaries, cols, rows, failures, records)
    if args.csv:
        with args.csv.open("w", newline="") as output:
            writer = csv.writer(output)
            writer.writerow(["grid", "workload", "mode", "trial", "frames", "fps", "messages_per_second",
                             "allocation_calls", "allocated_bytes", "terminal_bytes_including_warmup",
                             "reallocations", "deallocations"])
            writer.writerows(records)
    if args.verify_screen:
        from pty_screen import compare_frames

        for cols, rows in grids:
            for name, extra in workloads(args, cols):
                print(f"Comparing {cols}×{rows}", name, *extra, flush=True)
                options = (binaries[name], ["--unpaced", *extra], cols, rows)
                reference = trial(*options, verify_scroll=False)
                optimized = trial(*options, verify_scroll=True)
                if args.column_scroll and "--split" in extra and b"\x1b[?69h" not in optimized:
                    raise RuntimeError("No rectangular pane scrolls in the split replay")
                repeats = compare_frames(cols, rows, reference, optimized, name == "frame_rate",
                                         graphics=args.repeat_chars == "graphics")
                if args.repeat_chars and cols >= 400 and rows >= 120 and not repeats:
                    raise RuntimeError("No repeated characters in the full-screen replay")
                del reference, optimized
    if failures:
        raise SystemExit("Missed median throughput target\n" + "\n".join(failures))


def workloads(args, cols):
    cases = [("chat", []), ("chat", ["--hot"]), ("frame_rate", [])]
    if cols >= 180:
        cases.append(("chat", ["--split"]))
        cases.append(("chat", ["--pin"]))
        cases.append(("chat", ["--pin-hot"]))
    return [(name, extra) for name, extra in cases if not args.only or args.only == name]


def measure(args, binaries, cols, rows, failures, records):
    for name, extra in workloads(args, cols):
        modes = [("unpaced", "--unpaced")]
        if args.paced:
            modes.append(("paced", "--paced" if name == "chat" else None))
        for mode, flag in modes:
            print(name, *extra, mode, flush=True)
            flags = ([flag] if flag else []) + extra
            runs = []
            for index in range(1, args.runs + 1):
                fps, calls, size, output, resizes, frees = trial(binaries[name], flags, cols, rows)
                runs.append(fps)
                rate = round(fps * 50) if name == "chat" else ""
                workload = " ".join([name, *extra])
                records.append([f"{cols}x{rows}", workload, mode, index, 1000, fps,
                                rate, calls, size, output, resizes, frees])
            median = statistics.median(runs)
            rate = f"   {median * 50:,.0f} messages/s" if name == "chat" else ""
            print(f"  median {median:,.1f} fps{rate}   range {min(runs):,.1f}–{max(runs):,.1f}", flush=True)
            if mode == "unpaced" and args.min_fps and median < args.min_fps:
                failures.append(f"{cols}x{rows} {name} {' '.join(extra)} {median:.1f} < {args.min_fps} fps")


if __name__ == "__main__":
    main()
