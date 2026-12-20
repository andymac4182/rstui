"""macOS process counters for full-frame and interactive benchmarks."""

import ctypes
from functools import lru_cache
import os


@lru_cache(maxsize=1)
def _rusage():
    # Load once on the initial sample. Keep symbol lookup out of later
    # PTY reads and allow other platforms to import the test helpers.
    return ctypes.CDLL(None, use_errno=True).proc_pid_rusage


def counters(pid):
    # Darwin sys/resource.h, struct rusage_info_v4. A 16-byte UUID and
    # 29 uint64_t fields precede ri_instructions and ri_cycles.
    info = (ctypes.c_uint64 * 37)()
    read_usage = _rusage()
    if read_usage(pid, 4, ctypes.byref(info)):
        err = ctypes.get_errno()
        raise OSError(err, os.strerror(err))
    return info[31], info[32]


class StreamCounters:
    """Sample the child before motion and after reads following release."""

    def __init__(self, read=counters):
        self.read = read
        self.initial = None
        self.offset = 0
        self.ends = {}
        self.result = None

    def start(self, pid, offset):
        self.offset = offset
        self.initial = self.read(pid)

    def record(self, pid, arrival, offset):
        # Several synchronized frames can share this read. The release
        # replay identifies its last byte after the timed loop returns.
        if arrival not in self.ends:
            self.ends[arrival] = (self.read(pid), offset)

    def commit(self, arrival, reports, painted, requested_hz, effective_hz):
        if self.initial is None or arrival not in self.ends:
            raise RuntimeError("No child CPU sample for the matching release")
        readings, offset = self.ends[arrival]
        if offset <= self.offset:
            raise RuntimeError("No child output before the matching release")
        instructions, cycles = (after - before for before, after in zip(self.initial, readings))
        if min(instructions, cycles) <= 0:
            raise RuntimeError("Child instruction or cycle counter unavailable")
        if not 0 < painted < reports:
            raise RuntimeError("Invalid painted motion count")
        self.result = {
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
