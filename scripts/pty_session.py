"""Drive an interactive 400×120 app and verify that it restores the terminal."""

import errno
import fcntl
import os
import pty
import select
import signal
import struct
import termios
import time

from pty_screen import Screen


def run_session(binary, args, drive, *, minimum=2, server=None, column_scroll=False, child_env=None,
                clock=time.perf_counter_ns, with_resize=False):
    """Drive receives the screen, wait_for(text, row=None, column=None), and send(bytes).

    Each call to wait_for returns the timestamp of the read completing
    the last processed batch. Send timestamps immediately before writing.
    With with_resize, drive receives an additional resize(cols, rows) that
    waits for the full redraw following a real PTY window-size change.
    """
    pid, fd = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 120, 400, 0, 0))
            os.environ.pop("NO_COLOR", None)
            os.environ.pop("RSTUI_INPUT_TRACE", None)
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

    def read():
        nonlocal received
        remaining = deadline - time.monotonic()
        watch = [fd] if server is None else [fd, server]
        ready = select.select(watch, [], [], max(0, remaining))[0]
        if remaining <= 0 or not ready:
            raise TimeoutError(f"{binary.name} timed out after {len(capture)} bytes")
        if server in ready:
            server.handle_request()
            if fd not in ready:
                return True
        try:
            data = os.read(fd, 65536)
            received = clock()
        except OSError as error:
            if error.errno == errno.EIO:
                return False
            raise
        capture.extend(data)
        return bool(data)

    screen = Screen(400, 120)

    def wait_for(marker, row=None, *, column=None):
        while True:
            for _ in screen.frames(capture):
                pass
            if column is not None:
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

    def send(keys):
        start = clock()
        if os.write(fd, keys) != len(keys):
            raise RuntimeError(f"Partial input to {binary.name}")
        return start

    def resize(cols, rows):
        # A resize invalidates the whole viewport. Ignore in-flight old
        # frames until the terminal clears for the new dimensions.
        start = len(capture)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        clear = b"\x1b[2J"
        while (boundary := capture.find(clear, start)) < 0:
            if not read():
                raise RuntimeError(f"Exited during resize to {cols}x{rows}")
        screen.reset(cols, rows, boundary + len(clear))
        while not any(screen.frames(capture)):
            if not read():
                raise RuntimeError(f"Missing repaint after resize to {cols}x{rows}")

    try:
        if with_resize:
            drive(screen, wait_for, send, resize)
        else:
            drive(screen, wait_for, send)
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
        _, status = os.waitpid(pid, 0)
    if with_resize and capture.rfind(b"\x1b[?25l") > capture.rfind(b"\x1b[?25h"):
        raise RuntimeError(f"{binary.name} left the cursor hidden")
    frames = capture.count(b"\x1b[?2026h")
    if status or frames < minimum or capture.count(b"\x1b[?2026l") != frames or b"\x1b[?1049l" not in capture:
        raise RuntimeError(f"Broken terminal session ({status=}, {frames=})")
    return frames
