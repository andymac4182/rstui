#!/usr/bin/env python3
"""Time keys and pointer gestures through the matching synchronized PTY frame at 400×120."""

import argparse
import csv
import json
import math
import os
from pathlib import Path
import statistics
import sys
import subprocess
import tempfile

from pty_session import run_session
from gallery_input import GESTURES, GROUPS, continuous_gallery, exercise, gallery_cases
from devtools_input import devtools
from drag_stream import CARD, continuous_drag, locate, pointer
from input_stages import InputStages, monotonic_ns
from input_report import summary
from first_drag import first_drags
from press_during_drop import press_during_drop


ROOT = Path(__file__).resolve().parent.parent
WARMUP = 20


def build(package, name, kind="--example", async_runtime=False):
    messages = subprocess.check_output(
        ["cargo", "build", "--release", "-p", package, kind, name,
         *(["--features", "async"] if async_runtime else []),
         "--message-format=json-render-diagnostics"],
        cwd=ROOT, text=True,
    )
    return Path(next(obj["executable"] for obj in map(json.loads, messages.splitlines())
                     if obj.get("executable") and obj["target"]["name"] == name))


def session_options(stages, env=None):
    options = {"child_env": dict(env or {})}
    if stages:
        options["clock"] = monotonic_ns
        options["child_env"].update(stages.trace_environment())
    return options


def measure(screen, wait_for, send, row, steps, stages=None, action=None):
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
            if stages:
                stages.record(action, sent, arrived)
    return samples


def markdown(binary, directory, count, column_scroll=False, stages=None, *, wheel=False):
    source = directory / "manual.md"
    source.write_text("".join(
        f"- **Task-{i:05}** Verify [build {i}](#build) and review `src/lib.rs` before release.\n"
        for i in range(10_000)
    ))
    samples = []

    def drive(screen, wait_for, send):
        wait_for("Task-00000", 0)
        # The reader moves one row per key or three per wheel notch.
        def steps():
            top = 0
            for i in range(WARMUP + count):
                down = i % 64 < 32
                top += (3 if wheel else 1) * (1 if down else -1)
                if wheel:
                    report = b"\x1b[<65;72;20M" if down else b"\x1b[<64;72;20M"
                else:
                    report = b"\x1b[B" if down else b"\x1b[A"
                yield report, f"Task-{top:05}"

        samples.extend(measure(screen, wait_for, send, 0, steps(), stages, "wheel" if wheel else "markdown"))
        send(b"q")

    run_session(binary, [source], drive, minimum=1 + WARMUP + count,
                column_scroll=column_scroll, **session_options(stages))
    return samples


def chat(binary, count, column_scroll=False, stages=None):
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
        samples.extend(measure(screen, wait_for, send, -2, steps, stages, "chat"))
        if "LIVE" not in screen.line(0) or start == screen.line(0):
            raise RuntimeError("Chat traffic stalled during input")
        send(b"\r")
        wait_for("Enter to write a message", -2)
        wait_for("input-tes")
        if not any("input-tes" in screen.line(row) and "you" in screen.line(row)
                   for row in range(3, screen.height - 2)):
            raise RuntimeError("Missing submitted message in the transcript")
        send(b"q")

    run_session(binary, ['--inbox'] if stages and stages.inbox else [], drive, minimum=1 + WARMUP + count,
                column_scroll=column_scroll, **session_options(stages))
    return samples


BURST = 32


def board(binary, count, column_scroll=False, stages=None, *, warmup=WARMUP, launch=None):
    """Carry a real card between columns. Verify the ghost, target and drop."""
    timings = {stage: [] for stage in ("press", "move", "cross", "burst", "drop")}

    def drive(screen, wait_for, send):
        wait_for("Kanban Board")
        x, y = locate(screen, "Kanban Board")
        send(pointer(x, y, "press") + pointer(x, y, "drop"))
        wait_for(CARD)
        columns = ["Backlog", "In Progress"]
        origins = [locate(screen, name) for name in columns]
        # The destination already holds two other cards. Cards have a
        # three-row stride. The first move is included in warmup.
        first_x, first_y = locate(screen, CARD)
        if first_x != origins[0][0] or origins[0][1] != origins[1][1]:
            raise RuntimeError("Unexpected column layout")
        landed_y = first_y + 6
        for i in range(count + warmup):
            def step(stage, keys, row, x):
                if screen.line(row).startswith(CARD, x):
                    raise RuntimeError(f"Stale {stage} target ({x}, {row})")
                sent = send(keys)
                arrived = wait_for(CARD, row, column=x)
                if arrived <= sent:
                    raise RuntimeError(f"Stale {stage} frame")
                if i >= warmup:
                    timings[stage].append(arrived - sent)
                    if stages:
                        stages.record("board_" + stage, sent, arrived, BURST if stage == "burst" else 1)

            source, dest = i % 2, (i + 1) % 2
            sx, dx = origins[source][0], origins[dest][0]
            sy = landed_y if i else first_y
            if not screen.line(sy).startswith(CARD, sx):
                raise RuntimeError(f"Missing source card on cycle {i}")
            step("press", pointer(sx, sy, "press"), sy + 1, sx + 1)
            step("move", pointer(sx + 10, 25, "move"), 26, sx + 11)
            step("cross", pointer(dx + 10, 32, "move"), 33, dx + 11)
            if columns[dest] + " ⤵" not in screen.line(origins[dest][1]):
                raise RuntimeError("The destination did not highlight")
            # One write simulates an already queued motion burst. Check
            # the last point, allowing earlier samples to share a draw.
            burst = b"".join(pointer(dx + 10 + j, 32 + j, "move")
                             for j in range(1, BURST + 1))
            step("burst", burst, 33 + BURST, dx + 11 + BURST)
            step("drop", pointer(dx + 10 + BURST, 32 + BURST, "drop"), landed_y, dx)
            if (CARD in screen.line(33 + BURST) or "⤵" in screen.line(origins[dest][1])
                    or screen.line(sy).startswith(CARD, sx)):
                raise RuntimeError("Drop did not clear the source, target and ghost")
        send(b"qy")

    run_session(binary, [], drive, minimum=2 + (warmup + count) * len(timings),
                column_scroll=column_scroll, launch=launch,
                **session_options(stages, {"RSTUI_THEME": "default", "RSTUI_KEYMAP": "Default"}))
    return {"board_" + key: values for key, values in timings.items()}


def pin(binary, count, column_scroll=False, stages=None, *, split=None, warmup=WARMUP, launch=None):
    """Pin by dragging a room, then click a different room during live delivery."""
    timings = {stage: [] for stage in ("press", "move", "target", "drop", "click")}
    if split:
        timings["cancel"] = []

    def drive(screen, wait_for, send):
        opened = wait_for("LIVE", 0)
        start = screen.line(0)
        for i in range(count + warmup):
            def step(stage, keys, expected, row, x=None):
                line = screen.line(row)
                stale = expected in line if x is None else line.startswith(expected, x)
                if stale:
                    raise RuntimeError(f"Stale pin {stage} at {x}, {row}")
                # Release the cancelled drag and press again in one
                # write. Account for both handlers even if they share a repaint.
                if split and stage == "press" and i:
                    keys = pointer(257, 83, "drop") + keys
                resumed = completed = None
                if split and stage in ("move", "drop"):
                    # Separate ESC from the rest of a mouse report. The
                    # wire gap contributes to the measured input delay.
                    sent = send(keys[:1])
                    while monotonic_ns() < sent + split * 1000:
                        pass
                    resumed = send(keys[1:])
                    completed = monotonic_ns()
                else:
                    sent = send(keys)
                try:
                    arrived = wait_for(expected, row, column=x)
                except TimeoutError as exc:
                    if resumed is not None:
                        gap = (resumed - sent) / 1e3
                        write = (completed - resumed) / 1e3
                        raise TimeoutError(f"Split pin {stage} on cycle {i} had a {gap:.0f} µs write gap "
                                           f"and {write:.0f} µs continuation write") from exc
                    raise
                if arrived <= sent:
                    raise RuntimeError(f"Stale pin {stage} frame")
                if i >= warmup:
                    timings[stage].append(arrived - sent)
                    if stages:
                        pair = stage == "click" or (split and stage == "press")
                        kinds = None
                        if split:
                            kinds = {"press": ["release", "press"], "move": ["drag"], "target": ["drag"],
                                     "drop": ["release"], "click": ["press", "release"], "cancel": ["key"]}[stage]
                        stages.record("pin_" + stage, sent, arrived, 2 if pair else 1,
                                      resumed=resumed, expected=kinds)

            name, row = ("engineering", 6) if i % 2 == 0 else ("design", 7)
            active, click_y = ("announcements", 5) if i % 2 == 0 else ("general", 4)
            if not screen.line(row).startswith("# " + name, 1):
                raise RuntimeError(f"Unexpected channel rail on cycle {i}")
            step("press", pointer(5, row, "press"), "Drag to the right half to pin", -1)
            step("move", pointer(89, 31, "move"), "Drag # " + name, 31, 90)
            step("target", pointer(257, 83, "move"), "PIN # " + name, 83, 258)
            if "Drag # " in screen.line(31):
                raise RuntimeError("Drag left a stale label over a message")
            step("drop", pointer(257, 83, "drop"), "PINNED  # " + name, 2, 214)
            if "PIN # " in screen.line(83) or "p unpin" not in screen.line(-1):
                raise RuntimeError("Drop left a stale preview or toolbar")
            click = pointer(5, click_y, "press") + pointer(5, click_y, "drop")
            step("click", click, "# " + active, 2, 26)
            if not screen.line(2).startswith("PINNED  # " + name, 214):
                raise RuntimeError("Click replaced the pinned transcript")
            if split:
                send(pointer(5, row, "press"))
                wait_for("Drag to the right half to pin", -1)
                send(pointer(89, 31, "move"))
                wait_for("Drag # " + name, 31, column=90)
                step("cancel", b"\x1b", "p unpin", -1)
                if "Drag # " in screen.line(31) or not screen.line(2).startswith("PINNED  # " + name, 214):
                    raise RuntimeError("Escape did not cancel just the new drag")
        if launch is not None:
            # A single drag can finish before the next post. Observe
            # traffic after the final matched frame, outside input timing.
            until = opened + launch["observe_ms"] * 1_000_000
            wait_for(lambda v: monotonic_ns() >= until and start != v.line(0))
        if "LIVE" not in screen.line(0) or start == screen.line(0):
            raise RuntimeError("Chat traffic stalled while dragging")
        send(b"q")

    run_session(binary, ['--inbox'] if stages and stages.inbox else [], drive, minimum=1 + (warmup + count) * len(timings),
                column_scroll=column_scroll, launch=launch, **session_options(stages))
    return {"pin_" + key: values for key, values in timings.items()}


def resize_board(binary, stages=None):
    """Invalidate a live drag and move the card using the resized geometry."""
    timings = {}

    def drive(screen, wait_for, send, resize):
        wait_for("Kanban Board")
        x, y = locate(screen, "Kanban Board")
        send(pointer(x, y, "press") + pointer(x, y, "drop"))
        wait_for(CARD)
        original = locate(screen, "In Progress")
        for cols, rows in [(240, 80), (400, 120)] * 5:
            sx, sy = locate(screen, CARD)
            dx, _ = locate(screen, "In Progress")
            send(pointer(sx, sy, "press") + pointer(dx + 6, 22, "move"))
            wait_for(CARD, 23, column=dx + 7)
            sent, arrived = resize(cols, rows)
            stage = f"board_resize_{cols}x{rows}"
            timings.setdefault(stage, []).append(arrived - sent)
            if stages:
                stages.record(stage, sent, arrived)
            wait_for(CARD)
            target = locate(screen, "In Progress")
            if (target == original) != (cols == 400) or target[0] == dx:
                raise RuntimeError("Column layout did not follow the PTY dimensions")
            if screen.contains("⤵") or sum(screen.line(i).count(CARD) for i in range(rows)) != 1:
                raise RuntimeError("Resize left a stale ghost or target")
            send(pointer(target[0] + 6, 22, "drop"))
        sx, sy = locate(screen, CARD)
        dx, _ = original
        send(pointer(sx, sy, "press") + pointer(dx + 6, 22, "move"))
        wait_for(CARD, 23, column=dx + 7)
        send(pointer(dx + 6, 22, "drop"))
        wait_for(CARD, sy + 6, column=dx)
        send(b"qy")

    options = session_options(stages, {"RSTUI_THEME": "default", "RSTUI_KEYMAP": "Default"})
    run_session(binary, [], drive, minimum=24, with_resize=True, **options)
    if stages:
        timings.update(stages.totals())
        stages.report("resize")
    print("Board survived 10 live resizes and a final drop at 400×120")
    return timings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--count", type=int, default=300, help="measured samples per action")
    parser.add_argument("--csv", type=Path, help="write every sample in nanoseconds")
    parser.add_argument("--output-thread", action="store_true",
                        help="write terminal updates on a dedicated worker")
    parser.add_argument("--hold-output-ms", type=int,
                        help="press a room during a drop repaint and pause PTY reads for 0-50 ms. With --inbox, resume delivery 5 ms before pressing")
    repeat = parser.add_mutually_exclusive_group()
    repeat.add_argument("--repeat-chars", action="store_const", const="1",
                        help="model support for repeating ASCII with CSI Ps b (REP)")
    repeat.add_argument("--repeat-graphics", action="store_const", const="graphics", dest="repeat_chars",
                        help="also repeat box-drawing and block characters with REP")
    parser.add_argument("--column-scroll", action="store_true", help="enable left/right margins")
    parser.add_argument("--only", choices=["board", "events", "chat", "markdown", "wheel", "pin", *GESTURES, *GROUPS], help="limit the workload")
    parser.add_argument("--check-resize", action="store_true", help="exercise live resizes during a drag")
    parser.add_argument("--drag-hz", type=int,
                        help="send continuous drag motion at 125 to 8000 Hz and measure every report")
    parser.add_argument("--check-allocations", action="store_true",
                        help="enable stages and reject any heap activity in traced input batches, including warmup")
    parser.add_argument("--summary", action="store_true",
                        help="enable stages and show one timing row per action, preserving detailed CSV data")
    parser.add_argument("--inbox", action="store_true",
                        help="send posts through a bounded Tokio inbox while typing or dragging a channel")
    parser.add_argument("--async", action="store_true", dest="async_runtime",
                        help="trace the async event loop on a single-thread Tokio runtime")
    parser.add_argument("--stages", action="store_true",
                        help="also measure PTY write to decoded input, handler completion, ready state and flush")
    parser.add_argument("--p99-update-ms", type=float, help="enable stages and enforce p99 for each event and through the last handler")
    parser.add_argument("--p99-ms", type=float, help="fail if any action exceeds this p99 in ms")
    parser.add_argument("--bin-dir", type=Path, help="use a directory with prebuilt binaries")
    parser.add_argument("--split-mouse", type=int, nargs="?", const=150, metavar="GAP_US",
                        help="split SGR motion and release after Escape, then cancel a drag (default gap 150 µs)")
    parser.add_argument("--first-drag", action="store_true",
                        help="run each measured drag in a fresh process, with no warmup (default pin)")
    parser.add_argument("--observe-ms", type=int, default=0,
                        help="observe chat until this long after startup, after the first drag")
    parser.add_argument("--hold-live", action="store_true",
                        help="resume chat traffic 5 ms before the overlapping press during --hold-output-ms")
    parser.add_argument("--hold-moves", type=int, default=0,
                        help="send up to 32 more moves at 1 kHz while --hold-output-ms blocks the reader")
    parser.add_argument("--hold-drop", action="store_true",
                        help="release the new room one millisecond after the last held move and verify its pin")
    parser.add_argument("--hold-regrab", action="store_true",
                        help="after --hold-drop, grab another room and move it while the reader is paused")

    parser.add_argument("--hold-key", action="store_true",
                        help="press Down between dropping a channel and grabbing the next in --hold-regrab")

    parser.add_argument("--coalesce-output", action="store_true",
                        help="keep processing pointer reports when all --output-thread slots are busy")
    parser.add_argument("--cpu-intervals", action="store_true",
                        help="include macOS child activity between writes in .cpu.json (implies --cpu, needs --csv)")
    parser.add_argument("--cpu", action="store_true",
                        help="sample macOS child-process instructions and cycles across each --drag-hz stream")

    parser.add_argument("--output-frames", type=int,
                        help="allow up to this many frames in flight with --output-thread (1 to 32)")
    args = parser.parse_args()
    os.environ.pop("RSTUI_OUTPUT_COALESCE", None)
    if args.cpu_intervals:
        if not args.csv:
            parser.error("--cpu-intervals requires --csv")
        args.cpu = True
    if args.cpu and (sys.platform != "darwin" or args.drag_hz is None):
        parser.error("--cpu needs macOS and --drag-hz")
    if args.coalesce_output:
        if not args.output_thread:
            parser.error("--coalesce-output requires --output-thread")
        os.environ["RSTUI_OUTPUT_COALESCE"] = "1"
        print("Continue updating the pointer while the output queue is full.")
    os.environ.pop("RSTUI_OUTPUT_FRAMES", None)
    if args.output_frames is not None:
        if not args.output_thread or not 1 <= args.output_frames <= 32:
            parser.error("--output-frames requires --output-thread and a depth from 1 to 32")
        os.environ["RSTUI_OUTPUT_FRAMES"] = str(args.output_frames)
    if args.hold_moves and (args.hold_output_ms is None or not 1 <= args.hold_moves <= min(args.hold_output_ms, 32)):
        parser.error("--hold-moves needs 1 to 32 moves and at least 1 ms of --hold-output-ms per move")
    if args.hold_drop and (not args.hold_moves or args.hold_output_ms <= args.hold_moves):
        parser.error("--hold-drop needs --hold-moves and at least one more ms of --hold-output-ms")
    if args.hold_regrab and (not args.hold_drop or args.hold_output_ms < args.hold_moves + 3):
        parser.error("--hold-regrab needs --hold-drop and three ms beyond --hold-moves")
    if args.hold_key and (not args.hold_regrab or args.hold_output_ms < args.hold_moves + 4):
        parser.error("--hold-key needs --hold-regrab and four ms beyond --hold-moves")
    if args.hold_live and args.hold_output_ms is None:
        parser.error("--hold-live requires --hold-output-ms")
    if args.hold_output_ms is not None:
        if (args.only not in (None, "pin") or args.first_drag or args.split_mouse is not None
                or args.check_resize or args.drag_hz is not None or args.repeat_chars
                or not 0 <= args.hold_output_ms <= 50):
            parser.error("--hold-output-ms needs 0 to 50 ms, uncompressed discrete pin gestures")
        args.only = "pin"
        args.stages = True
    if args.output_thread:
        args.stages = True
        os.environ["RSTUI_OUTPUT_THREAD"] = "1"
        print(f"In-flight frame limit {args.output_frames or 1}. Submit times end at worker handoff. PTY times include delivery.")
    else:
        os.environ.pop("RSTUI_OUTPUT_THREAD", None)
    if args.first_drag:
        args.only = args.only or "pin"
        if (args.only not in ("board", "pin", *GESTURES, *GROUPS) or args.drag_hz is not None
                or args.split_mouse is not None or args.check_resize):
            parser.error("--first-drag needs discrete drag gestures without resize or split writes")
        args.stages = True
    if args.observe_ms and (not args.first_drag or args.only != "pin" or not 0 <= args.observe_ms <= 5000):
        parser.error("--observe-ms needs --first-drag --only pin and a delay up to 5000 ms")
    if args.split_mouse is not None:
        if not 1 <= args.split_mouse <= 10_000:
            parser.error("--split-mouse needs a gap from 1 to 10000 µs")
        if args.only not in (None, "pin") or args.drag_hz is not None:
            parser.error("--split-mouse needs discrete pin actions")
        args.only = "pin"
        args.stages = True
    if args.inbox:
        args.async_runtime = True
        if args.only is None:
            args.only = "pin" if args.drag_hz else "chat"
        if args.only not in ("pin", "chat"):
            parser.error("--inbox requires --only chat or --only pin")
    if args.repeat_chars:
        os.environ["RSTUI_REPEAT"] = args.repeat_chars
        os.environ.pop("RSTUI_NO_SCROLL", None)
    else:
        os.environ.pop("RSTUI_REPEAT", None)
    if args.check_allocations or args.async_runtime or args.summary or args.only == "events":
        args.stages = True
    if args.drag_hz is not None:
        if not 125 <= args.drag_hz <= 8000 or args.only not in (None, "board", "pin", *GESTURES, *GROUPS):
            parser.error("--drag-hz needs a drag gesture at 125 to 8000 Hz")
        args.stages = True
    limit = min(10000, 10 * args.drag_hz) if args.drag_hz else 2000
    if args.split_mouse:
        limit = 1200
    if args.hold_output_ms is not None:
        # Reserve the extra resume and pause keys in the live replay.
        reports = 8 if args.inbox or args.hold_live else 6
        if args.hold_key:
            reports += 2  # Down during the stall and Up to reset.
        if args.hold_regrab:
            reports += 3  # Another press, drag and cleanup release.
        limit = min(limit, 12_280 // (reports + args.hold_moves))
    minimum = 1 if args.first_drag else 100
    if not minimum <= args.count <= limit:
        parser.error(f"--count must be between {minimum} and {limit}")
    if args.p99_ms is not None and (not math.isfinite(args.p99_ms) or args.p99_ms <= 0):
        parser.error("--p99-ms needs a positive finite number")

    if args.p99_update_ms is not None:
        if not math.isfinite(args.p99_update_ms) or args.p99_update_ms <= 0:
            parser.error("--p99-update-ms needs a positive finite number")
        args.stages = True

    if args.async_runtime:
        print("Using the Tokio event loop on one UI thread", flush=True)

    if args.csv:
        args.csv.parent.mkdir(parents=True, exist_ok=True)

    def binary(package, name, kind="--example"):
        return args.bin_dir.resolve() / name if args.bin_dir else build(package, name, kind, args.async_runtime)

    reader = binary("rstui", "reader") if not args.drag_hz and args.only in (None, "markdown", "wheel") else None
    campfire = binary("rstui-kitchen-sink", "chat") if args.only in (None, "chat", "pin") else None
    pins = campfire if args.only in (None, "pin") else None
    if args.only == "pin" or args.drag_hz:
        campfire = None
    gallery = None
    selected = gallery_cases(args.only, args.drag_hz is not None)
    if args.only in (None, "board", "events") or selected:
        gallery = (binary("rstui-kitchen-sink", "board_input") if args.stages
                   else binary("rstui-kitchen-sink", "rstui-kitchen-sink", "--bin"))
    results = {}
    with tempfile.TemporaryDirectory() as d:
        if args.check_resize:
            stages = (InputStages(Path(d) / "resize.csv", check_allocations=args.check_allocations,
                                  check_events=args.bin_dir is None, async_runtime=args.async_runtime) if args.stages else None)
            resize_exe = gallery or (binary("rstui-kitchen-sink", "board_input") if args.stages
                                     else binary("rstui-kitchen-sink", "rstui-kitchen-sink", "--bin"))
            results.update(resize_board(resize_exe, stages))
        board_exe = gallery if args.only in (None, "board") else None
        cases = [(name, reader) for name in ("markdown", "wheel") if args.only in (None, name)]
        cases.extend([("chat", campfire), ("board", board_exe), ("pin", pins)])
        if args.only == "events":
            cases.append(("events", gallery))
        cases.extend((g, gallery) for g in selected)
        cpus = {}
        launches = []
        for name, exe in cases:
            if exe is None:
                continue
            if args.first_drag:
                def play(stages, launch):
                    if name in ("board", "pin"):
                        run = board if name == "board" else pin
                        return run(exe, 1, args.column_scroll, stages, warmup=0, launch=launch)
                    options = session_options(stages, {"RSTUI_THEME": "default", "RSTUI_KEYMAP": "Default"})
                    return exercise(exe, name, 0, 1, stages, dict(options, launch=launch), args.column_scroll)

                results.update(first_drags(name, Path(d), args, play, launches))
                continue
            stages = (InputStages(Path(d) / (name + ".csv"), check_allocations=args.check_allocations,
                                  check_events=args.bin_dir is None, async_runtime=args.async_runtime,
                                  inbox=args.inbox)
                      if args.stages else None)
            if args.drag_hz:
                stream = continuous_drag if name in ("board", "pin", "drawer") else continuous_gallery
                cpu = None
                if args.cpu:
                    from mac_cpu import StreamCounters
                    cpu = StreamCounters(sample_intervals=args.cpu_intervals)
                results.update(stream(exe, name, args.count, args.drag_hz, args.column_scroll, stages, cpu))
                if cpu is not None:
                    cpus[name] = cpu.result
                    print(f"{name} child CPU through release, {cpu.result['instructions_per_report']:,.0f} instructions "
                          f"and {cpu.result['cycles_per_report']:,.0f} cycles/report, "
                          f"{cpu.result['terminal_bytes']:,} terminal bytes in total")
                    if args.cpu_intervals:
                        spans = cpu.result["intervals"]
                        total = sum(s["user_ns"] + s["system_ns"] for s in spans)
                        print(f"{name} across {len(spans):,} intervals, {total / 1e6:.2f} ms child CPU, "
                              f"page-ins {sum(s['pageins'] for s in spans):,}")
            elif name == "events":
                options = session_options(stages, {"RSTUI_THEME": "default", "RSTUI_KEYMAP": "Default"})
                results.update(devtools(exe, stages, options, args.column_scroll))
            elif name in GESTURES:
                options = session_options(stages, {"RSTUI_THEME": "default", "RSTUI_KEYMAP": "Default"})
                results.update(exercise(exe, name, WARMUP, args.count, stages, options, args.column_scroll))
            elif name in ("markdown", "wheel"):
                results[name] = markdown(exe, Path(d), args.count, args.column_scroll, stages, wheel=name == "wheel")
            elif name == "chat":
                results[name] = chat(exe, args.count, args.column_scroll, stages)
            elif args.hold_output_ms is not None:
                results.update(press_during_drop(
                    exe, stages, args.count, args.hold_output_ms, session_options(stages),
                    moves=args.hold_moves, drop=args.hold_drop, live=args.hold_live,
                    regrab=args.hold_regrab, key=args.hold_key,
                ))
            elif name == "pin":
                results.update(pin(exe, args.count, args.column_scroll, stages, split=args.split_mouse))
            else:
                results.update(board(exe, args.count, args.column_scroll, stages))
            if stages:
                if not args.drag_hz:
                    results.update(stages.totals())
                stages.report(name)
                if args.inbox:
                    delivery = stages.deliveries()
                    print(f"{name} received {delivery['received']:,} messages, "
                          f"{delivery['queued']:,} queued at shutdown, {delivery['full']:,} full-queue retries, "
                          f"{delivery['rate']:,.0f} received/s")
                    if args.check_allocations:
                        print("0 heap calls across all live chat batches, including worker-only frames")
                    if args.csv:
                        args.csv.with_suffix(".traffic.json").write_text(json.dumps(delivery, indent=2) + "\n")
    if args.output_thread:
        results = {name.removesuffix("_flush") + "_submit" if name.endswith("_flush") else name: values
                   for name, values in results.items()}
    if args.hold_output_ms is not None:
        print(f"Median actual PTY hold {statistics.median(results['pin_reader_hold']) / 1e6:.3f} ms")
    failed = []
    for name, times in results.items():
        ordered = sorted(times)
        p95 = ordered[math.ceil(len(times) * .95) - 1]
        p99 = ordered[math.ceil(len(times) * .99) - 1]
        # The gap between writes is a property of the driver. It can
        # be intentionally much longer than a handler or PTY budget.
        limit = None if name.endswith("_write_gap") else args.p99_ms
        if name.endswith("_update") and args.p99_update_ms:
            limit = args.p99_update_ms
        if limit and p99 > limit * 1e6:
            failed.append(f"{name} ({limit:g} ms)")
        if args.summary:
            continue
        grid = name.split("_")[2].replace("x", "×") if name.startswith("board_resize_") else "400×120"
        print(f"{name} {grid}, {len(times)} samples, median {statistics.median(times) / 1e6:.3f} ms,"
              f" p95 {p95 / 1e6:.3f} ms, p99 {p99 / 1e6:.3f} ms, max {max(times) / 1e6:.3f} ms")
    if args.summary:
        print(summary(results))
        if args.split_mouse:
            for stage in ("pin_move", "pin_drop"):
                gaps = sorted(results[stage + "_wire_gap"])
                print(f"{stage} includes a write gap of {statistics.median(gaps)/1e3:.1f} µs at p50, "
                      f"{gaps[math.ceil(.99 * len(gaps)) - 1]/1e3:.1f} µs at p99, max {gaps[-1]/1e3:.1f} µs")
    if args.csv:
        if cpus:
            args.csv.with_suffix(".cpu.json").write_text(json.dumps(cpus, indent=2) + "\n")
        if launches:
            args.csv.with_suffix(".startup.json").write_text(json.dumps(launches, indent=2) + "\n")
        with args.csv.open("w", newline="") as f:
            writer = csv.writer(f)
            writer.writerow(["workload", "sample", "latency_ns"])
            for name, times in results.items():
                writer.writerows((name, i, ns) for i, ns in enumerate(times, 1))
    if failed:
        # Distinguish a complete trace over budget from an interrupted
        # run. xtask can include the former in its report and still fail.
        print("Missed p99 for " + ", ".join(failed), file=sys.stderr)
        raise SystemExit(3)


if __name__ == "__main__":
    main()
