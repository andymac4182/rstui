"""macOS process counters for full-frame and interactive benchmarks."""

from collections import namedtuple
import ctypes
from functools import lru_cache
import os
import time


@lru_cache(maxsize=1)
def _rusage():
    # Load once on the initial sample. Keep symbol lookup out of later
    # PTY reads and allow other platforms to import the test helpers.
    return ctypes.CDLL(None, use_errno=True).proc_pid_rusage


def _usage(pid):
    # Darwin sys/resource.h, struct rusage_info_v4. A 16-byte UUID and
    # 29 uint64_t fields precede ri_instructions and ri_cycles.
    info = (ctypes.c_uint64 * 37)()
    read_usage = _rusage()
    if read_usage(pid, 4, ctypes.byref(info)):
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err))
    return info


def counters(pid):
    info = _usage(pid)
    return info[31], info[32]


@lru_cache(maxsize=1)
def _timebase():
    """Darwin reports CPU times in Mach ticks, including on Apple Silicon."""
    ratio = (ctypes.c_uint32 * 2)()
    if ctypes.CDLL(None).mach_timebase_info(ctypes.byref(ratio)) or not all(ratio):
        raise RuntimeError("Mach timebase unavailable")
    return tuple(ratio)


# Keep the instruction and cycle counts first, as for counters().
Usage = namedtuple("Usage", "instructions cycles user_ns system_ns pageins before after")


def usage(pid):
    # Read the same clock as the PTY timestamps on each side of the
    # syscall. Keep both bounds so a preempted sample is visible.
    numerator, denominator = _timebase()
    before = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
    info = _usage(pid)
    after = time.clock_gettime_ns(time.CLOCK_MONOTONIC)
    # ri_user_time, ri_system_time and ri_pageins, after the UUID.
    return Usage(info[31], info[32], info[2] * numerator // denominator,
                 info[3] * numerator // denominator, info[6], before, after)


def intervals(snapshots, writes, arrival, updates):
    """Child activity between input writes, with a final interval to the drop read."""
    if len(writes) != len(updates) or len(snapshots) != len(writes) + 1:
        raise RuntimeError("Missing input times or CPU samples")
    rows = []
    for i, stamp in enumerate(writes):
        start, end = snapshots[i:i + 2]
        next_stamp = writes[i + 1] if i + 1 < len(writes) else arrival
        if not (start.before <= start.after <= stamp <= end.before <= end.after
                and stamp <= next_stamp):
            raise RuntimeError("CPU sample out of order")
        if i + 1 == len(writes) and arrival > end.before:
            raise RuntimeError("CPU sample precedes release read")
        delta = {key: getattr(end, key) - getattr(start, key)
                 for key in ("instructions", "cycles", "user_ns", "system_ns", "pageins")}
        # A sleeping child can have identical samples for several writes.
        if min(delta.values()) < 0:
            raise RuntimeError("Child CPU counter moved backwards")
        rows.append({
            "report": i + 1,
            "write_offset_ns": stamp - writes[0],
            "update_ns": updates[i],
            "gap_ns": next_stamp - stamp,
            "sample_from_ns": (start.before + start.after) // 2 - stamp,
            "sample_to_ns": (end.before + end.after) // 2 - stamp,
            "start_read_ns": start.after - start.before,
            "end_read_ns": end.after - end.before,
            **delta,
        })
    return rows


class StreamCounters:
    """Sample the child before motion and after reads following release."""

    def __init__(self, read=None, *, sample_intervals=False):
        self.read = read or (usage if sample_intervals else counters)
        self.boundaries = [] if sample_intervals else None
        self.initial = None
        self.offset = 0
        self.ends = {}
        self.result = None

    def start(self, pid, offset):
        self.offset = offset
        self.initial = self.read(pid)
        self.ends.clear()
        self.result = None
        if self.boundaries is not None:
            self.boundaries[:] = [self.initial]

    def before_write(self, pid):
        self.boundaries.append(self.read(pid))

    def record(self, pid, arrival, offset):
        # Several synchronized frames can share this read. The release
        # replay identifies its last byte after the timed loop returns.
        if arrival not in self.ends:
            self.ends[arrival] = (self.read(pid), offset)

    def commit(self, arrival, reports, painted, requested_hz, effective_hz, *, writes=(), updates=()):
        if self.initial is None or arrival not in self.ends:
            raise RuntimeError("No child CPU sample for the matching release")
        readings, offset = self.ends[arrival]
        if offset <= self.offset:
            raise RuntimeError("No child output before the matching release")
        instructions, cycles = (after - before for before, after in zip(self.initial[:2], readings[:2]))
        if min(instructions, cycles) <= 0:
            raise RuntimeError("Child instruction or cycle counter unavailable")
        if not 0 < painted < reports:
            raise RuntimeError("Invalid painted motion count")
        result = {
            "requested_hz": requested_hz,
            "effective_hz": effective_hz,
            "reports_including_release": reports,
            "painted_positions": painted,
            "terminal_bytes": offset - self.offset,
            "instructions": instructions,
            "cycles": cycles,
            "instructions_per_report": instructions / reports,
            "cycles_per_report": cycles / reports,
        }
        if self.boundaries is not None:
            if len(writes) != reports:
                raise RuntimeError("Missing write times for CPU intervals")
            result["intervals"] = intervals([*self.boundaries, readings], writes, arrival, updates)
        self.result = result
