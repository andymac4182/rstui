#!/usr/bin/env python3
"""Measure headless CPU counters on macOS using proc_pid_rusage."""

import argparse
import ctypes
import os
from pathlib import Path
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


def trial(binary, mode):
    env = dict(os.environ, RSTUI_BENCH_CPU="1")
    with subprocess.Popen([binary, mode], env=env, stdin=subprocess.PIPE,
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
    args = parser.parse_args()
    if sys.platform != "darwin" or args.runs < 1:
        parser.error("requires macOS and a positive run count")
    root = Path(__file__).resolve().parent.parent
    if not args.bin_dir:
        subprocess.run(["cargo", "build", "--release", "-p", "rstui-kitchen-sink",
                        "--examples"], cwd=root, check=True)
        target = Path(os.getenv("CARGO_TARGET_DIR", "target"))
        args.bin_dir = root / target / "release" / "examples"
    for name, mode in [("chat", "--bench"), ("frame_rate", "--headless")]:
        results = [trial(args.bin_dir / name, mode) for _ in range(args.runs)]
        instructions, cycles = map(statistics.median, zip(*results))
        print(f"{name}  {instructions:,.0f} instructions/frame  {cycles:,.0f} cycles/frame")


if __name__ == "__main__":
    main()
