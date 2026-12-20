#!/usr/bin/env python3
"""Time one key through the next matching synchronized PTY frame at 400×120."""

import argparse
import csv
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile

from pty_session import run_session


ROOT = Path(__file__).resolve().parent.parent
WARMUP = 20


def build(package, name):
    messages = subprocess.check_output(
        ["cargo", "build", "--release", "-p", package, "--example", name,
         "--message-format=json-render-diagnostics"],
        cwd=ROOT, text=True,
    )
    return Path(next(obj["executable"] for obj in map(json.loads, messages.splitlines())
                     if obj.get("executable") and obj["target"]["name"] == name))


def measure(screen, wait_for, send, row, steps):
    samples = []
    for i, (keys, marker) in enumerate(steps):
        if marker in screen.line(row):
            raise RuntimeError(f"Expected a new state on row {row}, already saw {marker!r}")
        sent = send(keys)
        arrived = wait_for(marker, row)
        if arrived <= sent:
            raise RuntimeError("Input received a stale frame")
        if i >= WARMUP:
            samples.append(arrived - sent)
    return samples


def markdown(binary, directory, count, column_scroll=False):
    source = directory / "manual.md"
    source.write_text("".join(
        f"- **Task-{i:05}** Verify [build {i}](#build) and review `src/lib.rs` before release.\n"
        for i in range(10_000)
    ))
    samples = []

    def drive(screen, wait_for, send):
        wait_for("Task-00000", 0)
        # Scroll one row per key and reverse every 32, as in frame_rate.
        def steps():
            top = 0
            for i in range(WARMUP + count):
                down = i % 64 < 32
                top += 1 if down else -1
                yield b"\x1b[B" if down else b"\x1b[A", f"Task-{top:05}"

        samples.extend(measure(screen, wait_for, send, 0, steps()))
        send(b"q")

    run_session(binary, [source], drive, minimum=1 + WARMUP + count, column_scroll=column_scroll)
    return samples


def chat(binary, count, column_scroll=False):
    samples = []

    def drive(screen, wait_for, send):
        wait_for("LIVE", 0)
        send(b"p")
        wait_for("p unpin", -1)
        send(b"/team-9999")
        wait_for("Find  team-9999▏", -2)
        send(b"\r")
        wait_for("Enter to write a message", -2)
        if "# team-9999" not in screen.line(2) or "PINNED  # general" not in screen.line(2):
            raise RuntimeError("The selected room and its pinned neighbour must both be visible")
        send(b"iinput-test")
        wait_for("You  input-test▏", -2)
        start = screen.line(0)
        steps = ((b"\x7f", "You  input-tes▏") if i % 2 == 0 else (b"t", "You  input-test▏")
                 for i in range(WARMUP + count))
        samples.extend(measure(screen, wait_for, send, -2, steps))
        if "LIVE" not in screen.line(0) or start == screen.line(0):
            raise RuntimeError("Chat traffic stalled during input")
        send(b"\r")
        wait_for("Enter to write a message", -2)
        wait_for("input-tes")
        if not any("input-tes" in screen.line(row) and "you" in screen.line(row)
                   for row in range(3, screen.height - 2)):
            raise RuntimeError("Missing submitted message in the transcript")
        send(b"q")

    run_session(binary, [], drive, minimum=1 + WARMUP + count, column_scroll=column_scroll)
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=300, help="measured keys per application")
    parser.add_argument("--csv", type=Path, help="write every sample in nanoseconds")
    parser.add_argument("--column-scroll", action="store_true", help="enable left/right margins")
    args = parser.parse_args()
    if not 100 <= args.count <= 2000:
        parser.error("--count must be between 100 and 2000")
    reader = build("rstui", "reader")
    campfire = build("rstui-kitchen-sink", "chat")
    with tempfile.TemporaryDirectory() as d:
        results = {
            "markdown": markdown(reader, Path(d), args.count, args.column_scroll),
            "chat": chat(campfire, args.count, args.column_scroll),
        }
    for name, times in results.items():
        p99 = sorted(times)[math.ceil(len(times) * .99) - 1]
        print(f"{name} 400×120, {len(times)} keys, median {statistics.median(times) / 1e6:.3f} ms,"
              f" p99 {p99 / 1e6:.3f} ms, max {max(times) / 1e6:.3f} ms")
    if args.csv:
        with args.csv.open("w", newline="") as f:
            writer = csv.writer(f)
            writer.writerow(["workload", "key", "latency_ns"])
            for name, times in results.items():
                writer.writerows((name, i, ns) for i, ns in enumerate(times, 1))


if __name__ == "__main__":
    main()
