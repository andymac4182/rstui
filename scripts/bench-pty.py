#!/usr/bin/env python3
"""Measure full-screen output to a draining POSIX pseudo-terminal."""

import argparse
import errno
import fcntl
import json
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


ROOT = Path(__file__).resolve().parent.parent


def trial(binary, flags, cols, rows):
    pid, fd = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            os.environ.pop("NO_COLOR", None)
            os.environ.update(TERM="xterm-256color", COLORTERM="truecolor")
            os.execv(binary, [str(binary), *flags])
        finally:
            os._exit(127)

    data = bytearray()
    deadline = time.monotonic() + 30
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
                raise TimeoutError(f"{binary.name} exceeded 30 seconds")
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
        os.close(fd)
        _, status = os.waitpid(pid, 0)

    # The initial draw and 100 warmup frames precede the 1,000 samples.
    output, _, summary = data.rpartition(b"\x1b[?1049l")
    updates = output.count(b"\x1b[?2026h")
    match = re.search(rb"1000 frames in [\d.]+s, ([\d.]+) fps, (\d+) allocation calls, (\d+) bytes", summary)
    if status or updates != 1101 or not match or b"38;2;" not in output:
        raise RuntimeError(f"{binary.name}: incomplete playback ({status=}, {updates=})")
    fps, calls, size = match.groups()
    print(f"  {float(fps):8.1f} fps   {int(calls)} allocations   {int(size)} allocated bytes"
          f"   {len(output):,} terminal bytes")
    return float(fps)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--size", default=os.getenv("RSTUI_BENCH_SIZE", "284x92"),
                        help="COLSxROWS or 'current' for the invoking terminal")
    parser.add_argument("--paced", action="store_true", help="also measure the 1 ms timer")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    try:
        cols, rows = (os.get_terminal_size() if args.size == "current"
                      else map(int, args.size.split("x")))
    except (OSError, ValueError):
        parser.error("supply COLSxROWS or run --size current from a terminal")
    if not (80 <= cols < 65535 and 24 <= rows < 65535 and cols * rows <= 1000000):
        parser.error("select a terminal grid of at least 80x24 and at most one million cells")
    print(f"Grid {cols}×{rows} ({cols * rows:,} cells)")
    # Ask Cargo for the executable paths, including custom target directories.
    build = subprocess.check_output(
        ["cargo", "build", "--release", "-p", "rstui-kitchen-sink",
         "--examples", "--message-format=json-render-diagnostics"],
        cwd=ROOT, text=True,
    )
    binaries = {obj["target"]["name"]: Path(obj["executable"])
                for obj in map(json.loads, build.splitlines()) if obj.get("executable")}
    workloads = [("chat", []), ("chat", ["--hot"]), ("frame_rate", [])]
    if cols >= 180:
        workloads.append(("chat", ["--split"]))
    for name, extra in workloads:
        modes = [("unpaced", "--unpaced")]
        if args.paced:
            modes.append(("paced", "--paced" if name == "chat" else None))
        for mode, flag in modes:
            print(name, *extra, mode, flush=True)
            flags = ([flag] if flag else []) + extra
            runs = [trial(binaries[name], flags, cols, rows) for _ in range(args.runs)]
            median = statistics.median(runs)
            rate = f"   {median * 50:,.0f} messages/s" if name == "chat" else ""
            print(f"  median {median:,.1f} fps{rate}", flush=True)


if __name__ == "__main__":
    main()
