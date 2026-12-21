"""Drive an interactive 400×120 app and verify that it restores the terminal."""

from bisect import bisect_left
import errno
import fcntl
import os
import pty
import select
import signal
import struct
import sys
import termios
import time

from pty_screen import Screen


def run_session(binary, args, drive, *, minimum=2, server=None, column_scroll=False, child_env=None,
                clock=time.perf_counter_ns, with_resize=False, with_stream=False, launch=None,
                with_frame_start=False, cpu=None):
    """Drive receives the screen, wait_for(text, row=None, column=None), and send(bytes).

    A callable marker checks a *new* synchronized frame, including cell
    styles. Text markers also match a previously received frame.
    Each call to wait_for returns the timestamp of the read completing
    the last processed batch. Send timestamps immediately before writing.
    With with_resize, drive receives an additional resize(cols, rows) that
    waits for the full redraw following a real PTY window-size change.
    It returns the time just before the ioctl and the final frame read.
    With with_stream, it receives stream(reports, hz, final_marker, y, x).
    A callable marker tests the released screen and needs no coordinates.
    If supplied, cpu samples child counters at stream start and after
    reads following the release. A later replay selects the matching read.
    Optional interval sampling also reads counters before each later write.
    This sends scheduled reports while draining output, returning write
    timestamps and an iterator over received frames for offline checks.
    With with_frame_start, begin_frame() reads only the synchronization
    marker of the next frame. The driver can then withhold further reads.
    When supplied, launch is a fresh dict populated with the first
    synchronized output, first input write and peak memory use. The
    two timestamps are relative to the start of the launch.
    """
    if launch is not None:
        started = clock()
    pid, fd = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 120, 400, 0, 0))
            os.environ.pop("NO_COLOR", None)
            os.environ.pop("RSTUI_INPUT_TRACE", None)
            os.environ.pop("RSTUI_ASYNC_INPUT_TRACE", None)
            os.environ.pop("RSTUI_NO_SCROLL", None)
            if column_scroll:
                os.environ["RSTUI_COLUMN_SCROLL"] = "1"
            else:
                os.environ.pop("RSTUI_COLUMN_SCROLL", None)
            os.environ.update(TERM="xterm-256color", COLORTERM="truecolor")
            if server is not None:
                os.environ.update(NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
            if child_env:
                os.environ.update(child_env)
            os.execv(binary, [str(binary), *map(str, args)])
        finally:
            os._exit(127)

    capture = bytearray()
    deadline = time.monotonic() + max(20, minimum / 40)

    # Record when the final bytes arrive, before decoding the screen.
    received = 0

    def read(timeout=None, *, writing=False, limit=65536):
        nonlocal received
        remaining = deadline - time.monotonic()
        watch = [fd] if server is None else [fd, server]
        duration = remaining if timeout is None else min(timeout, remaining)
        ready, _, _ = select.select(watch, [fd] if writing else [], [], max(0, duration))
        if not ready and time.monotonic() < deadline:
            return True
        if remaining <= 0 or not ready:
            raise TimeoutError(f"{binary.name} timed out after {len(capture)} bytes")
        if server in ready:
            server.handle_request()
            if fd not in ready:
                return True
        try:
            data = os.read(fd, limit)
            received = clock()
        except BlockingIOError:
            return True
        except OSError as error:
            if error.errno == errno.EIO:
                return False
            raise
        offset = len(capture)
        capture.extend(data)
        if launch is not None and "first_frame_ns" not in launch:
            end = b"\x1b[?2026l"
            if capture.find(end, max(0, offset + 1 - len(end))) >= 0:
                launch["first_frame_ns"] = received - started
        return bool(data)

    graphics = (child_env or {}).get("RSTUI_REPEAT", os.environ.get("RSTUI_REPEAT")) == "graphics"
    screen = Screen(400, 120, graphics=graphics)

    def wait_for(marker, row=None, *, column=None):
        # A partial read cannot change the decoded screen. Scanning the
        # whole grid between reads backs up the PTY and charges the test
        # driver's work to a blocked terminal write in the child.
        inspected = screen.offset if callable(marker) else -1
        while True:
            for _ in screen.frames(capture):
                pass
            if screen.offset != inspected:
                inspected = screen.offset
                if callable(marker):
                    found = marker(screen)
                elif column is not None:
                    found = screen.line(row).startswith(marker, column)
                else:
                    found = screen.contains(marker) if row is None else marker in screen.line(row)
                if found:
                    return received
            try:
                if not read():
                    raise RuntimeError(f"Exited before {marker!r}")
            except TimeoutError as exc:
                status = screen.line(-2 if row is None else row).strip()
                raise TimeoutError(f"{binary.name} did not display {marker!r}, status {status!r}") from exc

    def send(keys, record_read=None):
        # Both sides can fill their PTY queues at high motion rates. Keep
        # draining output during backpressure, including partial writes,
        # and charge the wait to this report's original send timestamp.
        start = clock()
        while keys:
            try:
                n = os.write(fd, keys)
            except BlockingIOError:
                n = 0
            if n == len(keys):
                break
            keys = keys[n:]
            old = len(capture)
            if not read(writing=True):
                raise RuntimeError(f"{binary.name} exited with pending input")
            if record_read is not None and len(capture) > old:
                record_read()
        if launch is not None and "first_input_ns" not in launch:
            launch["first_input_ns"] = start - started
        return start

    def begin_frame():
        start = len(capture)
        end = start + len(screen.start)
        while len(capture) < end:
            if not read(limit=end - len(capture)):
                raise RuntimeError("Application closed before the drop frame")
        if not capture.startswith(screen.start, start):
            raise RuntimeError("Missing synchronized frame after drop")

    def resize(cols, rows):
        # A resize invalidates the whole viewport. Ignore in-flight old
        # frames until the terminal clears for the new dimensions.
        start = len(capture)
        sent = clock()
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        clear = b"\x1b[2J"
        while (boundary := capture.find(clear, start)) < 0:
            if not read():
                raise RuntimeError(f"Exited during resize to {cols}x{rows}")
        screen.reset(cols, rows, boundary + len(clear))
        while not any(screen.frames(capture)):
            if not read():
                raise RuntimeError(f"Missing repaint after resize to {cols}x{rows}")
        return sent, received

    def stream(reports, hz, marker, row=None, column=None):
        # Keep parsing, fixture checks and file I/O out of the measured
        # loop. Allow small scheduling errors to average out. If the
        # sender was descheduled, resume from the last real write instead
        # of flooding the app with motion that never happened on time.
        offsets, arrivals = [len(capture)], [received]
        sent = []
        nonlocal deadline
        deadline += len(reports) / hz
        if cpu is not None:
            cpu.start(pid, len(capture))
        start = clock()

        def record_read():
            offsets.append(len(capture))
            arrivals.append(received)
            if cpu is not None and len(sent) == len(reports):
                cpu.record(pid, received, len(capture))

        def pump(until, precise=True):
            while (remaining := until - clock()) > 0:
                old = len(capture)
                # Timed waits on macOS can overshoot a whole polling
                # interval. Only the external driver polls actively.
                delay = max(0, remaining - 1_000_000) if precise else remaining
                if not read(delay / 1e9):
                    raise RuntimeError("Unexpected exit during pointer stream")
                if len(capture) > old:
                    record_read()

        interval = round(1_000_000_000 / hz)
        due = start
        sample = cpu.before_write if cpu is not None and cpu.boundaries is not None else None
        for report in reports:
            pump(due)
            if sample is not None and sent:  # start() covers the first report
                sample(pid)
            sent.append(send(report, record_read))
            if sent[-1] - due > interval // 3:
                due = sent[-1]
            due += interval
        # Drain the release too. Slow releases beyond this window are
        # still timed by their actual final read below.
        pump(sent[-1] + 20_000_000, False)
        while True:
            # Reconstructing a long stream takes time. A live producer
            # keeps drawing after release. Drain that output as we parse
            # to avoid stalling its UI and filling the inbox artificially.
            # Stop at the current last complete frame, even if the app
            # produces new ones faster than Python decodes them.
            limit = len(capture)
            last = capture.rfind(screen.finish, screen.offset)
            if last >= 0:
                for i, frame in enumerate(screen.frames(capture), 1):
                    if frame.offset >= last + len(screen.finish):
                        break
                    if i % 16 == 0:
                        old = len(capture)
                        if not read(0):
                            raise RuntimeError("Unexpected exit during pointer replay")
                        if len(capture) > old:
                            record_read()
            matched = marker(screen) if callable(marker) else screen.line(row).startswith(marker, column)
            if matched:
                break
            if len(capture) == limit:
                if not read():
                    raise RuntimeError("No matching release after pointer stream")
                record_read()

        def frames():
            replay = Screen(400, 120, graphics=graphics)
            for state in replay.frames(capture):
                i = bisect_left(offsets, state.offset)
                if i == len(offsets):
                    break
                yield state, arrivals[i]

        return sent, frames()

    try:
        os.set_blocking(fd, False)
        options = ([resize] if with_resize else []) + ([stream] if with_stream else [])
        if with_frame_start:
            options.append(begin_frame)
        drive(screen, wait_for, send, *options)
        while read():
            pass
    except BaseException:
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        raise
    finally:
        os.close(fd)
        if launch is None or not hasattr(os, "wait4"):
            _, status = os.waitpid(pid, 0)
        else:
            _, status, usage = os.wait4(pid, 0)
            launch["minor_faults"] = usage.ru_minflt
            # Darwin reports bytes, Linux reports KiB. Do not guess for
            # systems whose resource units we have not verified.
            if sys.platform in ("linux", "darwin"):
                launch["max_rss_bytes"] = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    if with_resize and capture.rfind(b"\x1b[?25l") > capture.rfind(b"\x1b[?25h"):
        raise RuntimeError(f"{binary.name} left the cursor hidden")
    frames = capture.count(b"\x1b[?2026h")
    if status or frames < minimum or capture.count(b"\x1b[?2026l") != frames or b"\x1b[?1049l" not in capture:
        raise RuntimeError(f"Broken terminal session ({status=}, {frames=})")
    if graphics:
        print(f"{binary.name} decoded {screen.graphic_repeats:,} graphics REP sequences "
              "since the last resize")
    return frames
