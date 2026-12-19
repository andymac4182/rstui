#!/usr/bin/env python3
"""Drive the threaded data examples in a 400×120 PTY using a private store."""

import argparse
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import signal
import struct
import subprocess
import tempfile
import termios
import time

from pty_screen import Screen


ROOT = Path(__file__).resolve().parent.parent


def play(binary, args, steps, minimum=2, server=None):
    pid, fd = pty.fork()
    if pid == 0:
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 120, 400, 0, 0))
            os.environ.pop("NO_COLOR", None)
            os.environ.update(TERM="xterm-256color", COLORTERM="truecolor")
            if server is not None:
                os.environ.update(NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
            os.execv(binary, [str(binary), *map(str, args)])
        finally:
            os._exit(127)

    capture = bytearray()
    deadline = time.monotonic() + 20

    def read():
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
        except OSError as error:
            if error.errno == errno.EIO:
                return False
            raise
        capture.extend(data)
        return bool(data)

    screen = Screen(400, 120)

    def wait_for(marker):
        while True:
            for _ in screen.frames(capture):
                pass
            if screen.contains(marker.decode()):
                return
            try:
                if not read():
                    raise RuntimeError(f"Exited before {marker!r}")
            except TimeoutError as exc:
                status = screen.line(-2).strip()
                raise TimeoutError(f"{binary.name} did not display {marker!r}, status {status!r}") from exc

    try:
        for marker, keys in steps:
            wait_for(marker)
            if os.write(fd, keys) != len(keys):
                raise RuntimeError(f"Partial input to {binary.name}")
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
    frames = capture.count(b"\x1b[?2026h")
    if status or frames < minimum or capture.count(b"\x1b[?2026l") != frames or b"\x1b[?1049l" not in capture:
        raise RuntimeError(f"Broken terminal session ({status=}, {frames=})")
    return frames


def check_refresh(binary, root):
    """Serve a feed, revalidate it, then change it without pressing reload."""
    from http.server import BaseHTTPRequestHandler, HTTPServer

    tags = []
    cache = root / "watched.json"
    written = []

    class Feed(BaseHTTPRequestHandler):
        timeout = 5

        def log_message(self, *args):
            pass

        def do_GET(self):
            tags.append(self.headers.get("If-None-Match"))
            if cache.exists():
                written.append(cache.stat().st_ino)
            if len(tags) == 2:
                self.send_response(304)
                self.end_headers()
                return
            first = len(tags) == 1
            body = json.dumps([{"id": 1, "room": "#build",
                                "subject": "First version" if first else "New version"}]).encode()
            self.send_response(200)
            self.send_header("ETag", '"first"' if first else '"later"')
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with HTTPServer(("127.0.0.1", 0), Feed) as server:
        url = f"http://127.0.0.1:{server.server_port}/feed"
        args = ["--state", root / "watch-prefs.json", "--url", url,
                "--cache", cache, "--refresh", "1"]
        play(binary, args, [(b"First version", b""), (b"New version", b"q")], server=server)
    if tags[:3] != [None, '"first"', '"first"'] or len(written) < 2 or written[0] != written[1]:
        raise RuntimeError(f"Bad conditional requests or repeated write: {tags=}, {written=}")
    if json.loads(cache.read_text())["value"] != {
            "rooms": [{"id": 1, "room": "#build", "subject": "New version",
                       "owner": "", "replies": 0, "body": ""}]}:
        raise RuntimeError("Expected only updated feed data on disk")
    print("PASS HTTP refresh 400×120, conditional GET, 304 without rewrite, updated rows")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sqlite", action="store_true", help="also exercise SQLite")
    parser.add_argument("--http", action="store_true", help="exercise refresh with a local HTTP server")
    options = parser.parse_args()
    build = subprocess.check_output(
        ["cargo", "build", "--release", "-p", "rstui", "--example", "inbox",
         "--example", "tally", "--example", "traffic", "--message-format=json-render-diagnostics",
         *(["--features", "sqlite", "--example", "history"] if options.sqlite else []),
         *(["--features", "http"] if options.http else [])],
        cwd=ROOT, text=True,
    )
    binaries = {obj["target"]["name"]: Path(obj["executable"])
                for obj in map(json.loads, build.splitlines()) if obj.get("executable")}
    # Quit in the same burst as save. The worker must finish first.
    edit = [
        (b"Ready", b"g\x1b[200~team-8921\x1b[201~\r"),
        (b"team-8921", b"n"),
        (b"Private note", b"\x1b[200~review tomorrow\x1b[201~\rq"),
    ]
    with tempfile.TemporaryDirectory() as tmp:
        if options.http:
            check_refresh(binaries["inbox"], Path(tmp))
        for sqlite in [False, True] if options.sqlite else [False]:
            state = Path(tmp) / ("inbox.sqlite3" if sqlite else "inbox.json")
            args = ["--state", state, *(["--sqlite"] if sqlite else [])]
            first = play(binaries["inbox"], args, edit)
            if not sqlite:
                saved = json.loads(state.read_text())["value"]
                if saved["selected"] != 8922 or saved["notes"] != {"8922": "review tomorrow"}:
                    raise RuntimeError(f"Unexpected saved data: {saved!r}")
            second = play(binaries["inbox"], args, [(b"review tomorrow", b"q")])
            print(f"PASS {state.name} 400×120, edit and quit ({first} frames), reopen ({second} frames)")

        if options.sqlite:
            history = binaries["history"]
            args = ["--state", Path(tmp) / "history.sqlite3"]
            first = play(history, args, [
                (b"#general   128 rows", b"["),
                (b"#general   256 rows", b"\t"),
                (b"#builds   128 rows", b"\r"),
                (b"Write a message", b"\x1b[200~ready for release\x1b[201~\rq"),
            ])
            second = play(history, args, [(b"#general   128 rows", b"\t"), (b"ready for release", b"q")])
            print(f"PASS history 400×120, paging, change channel, send and quit ({first} frames), reopen ({second} frames)")

        state = Path(tmp) / "preferences.json"
        source = Path(tmp) / "feed.json"
        cache = Path(tmp) / "offline.json"
        source.write_text(json.dumps([
            {"id": 71, "room": "#builds", "subject": "Release review"},
            {"id": 72, "room": "#ops", "subject": "Upcoming maintenance"},
        ]))
        live = ["--source", source, "--state", state, "--cache", cache]
        play(binaries["inbox"], live, [(b"Ready", b"q")])
        snapshot = cache.read_bytes()
        source.unlink()
        play(binaries["inbox"], live, [(b"Using cached data", b"jn"),
                                        (b"Private note", b"away from network\rq")])
        offline = ["--offline", cache, "--state", state]
        play(binaries["inbox"], offline, [(b"Offline feed", b""), (b"away from network", b"q")])
        if cache.read_bytes() != snapshot:
            raise RuntimeError("An offline edit changed the source cache")
        if json.loads(state.read_text())["value"]["notes"] != {"72": "away from network"}:
            raise RuntimeError("Missing offline edit")
        cache.write_text("invalid")
        play(binaries["inbox"], ["--state", state, "--cache", cache],
             [(b"Could not open feed cache", b"q")])
        if cache.read_text() != "invalid":
            raise RuntimeError("Opening live data overwrote an unreadable cache")
        print("PASS cached feed 400×120, failed refresh, offline edit, reopen and corrupt cache")

        state = Path(tmp) / "traffic.json"
        args = ["--state", state]
        first = play(binaries["traffic"], args, [
            (b"Row 1 / 10024", b"\r"),
            (b"Row 1 / 7519", b"\x1b[C\x1b[C+]psq"),
        ])
        settings = json.loads(state.read_text())["value"]
        if settings["collapsed"] != [1000000]:
            raise RuntimeError("Missing collapsed region")
        columns = settings["columns"]["columns"]
        if (columns[3]["id"], columns[3]["width"], columns[3]["pin"]) != (3, 22, "start"):
            raise RuntimeError("Column layout did not persist")
        second = play(binaries["traffic"], args, [
            (b"Row 1 / 7519", b""),
            (b"Channel", b"r"),
            (b"Row 1 / 10024", b"q"),
        ])
        print(f"PASS traffic 400×120, fold, resize, move, pin and sort ({first} frames), reopen and reset ({second} frames)")

        state = Path(tmp) / "tally.json"
        frames = play(binaries["tally"], [state], [(b"adjust", b"+" * 120 + b"--q")])
        if json.loads(state.read_text())["value"] != 118:
            raise RuntimeError("Tally dropped an edit while saving")
        print(f"PASS tally 400×120, 122 edits and immediate quit ({frames} frames)")


if __name__ == "__main__":
    main()
