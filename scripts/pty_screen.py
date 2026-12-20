"""Replay the single-column fixtures and control sequences used by rstui's PTY tests."""

from functools import lru_cache
from itertools import zip_longest
import re


DEFAULT = (None, None, 0)
BLANK = (" ", DEFAULT)


def style_after(style, params):
    """Decode the SGR subset the backend emits for these truecolour workloads."""
    fg, bg, flags = style
    args = iter(params or [0])
    for op in args:
        if op == 0:
            fg, bg, flags = DEFAULT
        elif 1 <= op <= 9:
            flags |= 1 << op
        elif op == 22:
            flags &= ~((1 << 1) | (1 << 2))
        elif op == 25:
            flags &= ~((1 << 5) | (1 << 6))
        elif op in (23, 24, 27, 28, 29):
            flags &= ~(1 << (op - 20))
        elif op in (38, 48):
            count = {2: 3, 5: 1}[next(args)]
            color = tuple(next(args) for _ in range(count))
            if op == 38:
                fg = color
            else:
                bg = color
        elif op == 39:
            fg = None
        elif op == 49:
            bg = None
        else:
            raise ValueError(f"Unsupported SGR {op}")
    return fg, bg, flags


@lru_cache(maxsize=1024)
def parameters(raw):
    return tuple(map(int, raw.split(";"))) if raw else ()


@lru_cache(maxsize=512)
def sgr(style, params):
    return style_after(style, parameters(params))


class Screen:
    """Keep one grid across updates. A read may end in the middle of a control."""

    start = b"\x1b[?2026h"
    finish = b"\x1b[?2026l"
    csi = re.compile(r"\x1b\[([?0-9;]*)([a-zA-Z])")

    def __init__(self, width, height, *, graphics=False):
        self.graphics = graphics
        self.reset(width, height, 0)

    def reset(self, width, height, offset):
        self.width = width
        self.height = height
        self.offset = offset
        self.rows = [[BLANK] * width for _ in range(height)]
        self.scrolls = 0
        self.repeats = 0
        self.graphic_repeats = 0

    def line(self, index):
        return "".join(char for char, _ in self.rows[index])

    def contains(self, marker):
        return any(marker in self.line(i) for i in range(self.height))

    def frames(self, data):
        while (start := data.find(self.start, self.offset)) >= 0:
            end = data.find(self.finish, start)
            if end < 0:
                break
            self.draw(data[start + len(self.start):end].decode())
            self.offset = end + len(self.finish)
            yield self

    def draw(self, body):
        # Each batch starts with an absolute address or scroll and restores
        # both SGR and the scrolling margins before ending the update.
        x = y = -1
        top = 0
        bottom = self.height
        columns = False
        left, right = 0, self.width
        style = DEFAULT
        # Each complete control gives one triple of preceding text,
        # parameters and command. A trailing literal is incomplete.
        parts = self.csi.split(body)
        tail = parts.pop()
        fields = iter(parts)
        for text, params, command in zip(fields, fields, fields):
            back = 0
            if command == "B":
                literal = text.rstrip("\b")
                back, text = len(text) - len(literal), literal
            if text:
                if ("\b" in text or "\x1b" in text or not 0 <= x <= self.width - len(text)
                        or not 0 <= y < self.height):
                    raise ValueError(f"Invalid text at {x}, {y}: {text!r}")
                # Share an immutable tuple across all cells in
                # a run of blanks or the same border character.
                if len(text) >= 8 and text.count(text[0]) == len(text):
                    self.rows[y][x:x + len(text)] = [(text[0], style)] * len(text)
                else:
                    self.rows[y][x:x + len(text)] = [(char, style) for char in text]
                x += len(text)
            if command == "m":
                style = sgr(style, params)
                continue
            if params == "?69" and command in ("h", "l"):
                if columns == (command == "h") or (left, right) != (0, self.width):
                    raise ValueError("Unbalanced column margins")
                columns = command == "h"
                continue
            args = parameters(params)
            if command == "H":
                y, x = args[0] - 1, args[1] - 1
            elif command == "b":
                graphic = bool(text and self.graphics and "\u2500" <= text[-1] <= "\u259f")
                if (not text or not (" " <= text[-1] <= "~" or graphic) or len(args) != 1
                        or not 1 <= args[0] <= self.width - x):
                    raise ValueError("Invalid REP source or count")
                self.rows[y][x:x + args[0]] = [(text[-1], style)] * args[0]
                x += args[0]
                self.repeats += 1
                self.graphic_repeats += int(graphic)
            elif command == "B":
                if args or not 0 <= back <= min(3, x) or x >= self.width or not 0 <= y < self.height - 1:
                    raise ValueError("Invalid CUD")
                x -= back
                y += 1
            elif command == "G":
                x = args[0] - 1
            elif command == "s" and columns:
                left, right = max(1, args[0]) - 1, args[1] or self.width
                if not 0 <= left < right - 1 < self.width:
                    raise ValueError(f"Invalid column margins {args}")
                x = y = 0
            elif command == "r":
                top, bottom = (args[0] - 1, args[1]) if args else (0, self.height)
                if not 0 <= top < bottom - 1 < self.height:
                    raise ValueError(f"Invalid scroll margins {args}")
                x = y = 0
            elif command in ("S", "T"):
                if style != DEFAULT:
                    raise ValueError("Scroll with non-default background")
                for _ in range(args[0] if args else 1):
                    self.scrolls += 1
                    if columns:
                        step = 1 if command == "S" else -1
                        order = range(top, bottom-1) if step == 1 else range(bottom-1, top, -1)
                        for row in order:
                            self.rows[row][left:right] = self.rows[row+step][left:right]
                        edge = bottom-1 if step == 1 else top
                        self.rows[edge][left:right] = [BLANK] * (right-left)
                    else:
                        self.rows.pop(top if command == "S" else bottom - 1)
                        self.rows.insert(bottom - 1 if command == "S" else top, [BLANK] * self.width)
            else:
                raise ValueError(f"Unsupported control {params}{command}")
        if columns or tail or (top, bottom) != (0, self.height) or style != DEFAULT:
            raise ValueError("Incomplete terminal update")


def fixed_header(screen):
    """Validate the live Markdown meter, then replace its digits with a fixed reading."""
    row = screen.rows[0].copy()
    match = re.search(r"([0-9]{1,8}|---) fps · ", screen.line(0))
    if not match:
        raise ValueError("Missing live FPS field")
    end = match.end(1)
    start = end - max(3, len(match.group(1)))
    label = row[end][1]
    if (start < 1 or any(style != label for _, style in row[start:end])
            or any(char != " " for char, _ in row[start:match.start(1)])):
        raise ValueError("Malformed live FPS field")
    # The right-aligned field expands left into the plain header background.
    row[start:end - 3] = [row[-1]] * (end - 3 - start)
    row[end - 3:end] = [("-", label)] * 3
    return row


def compare_frames(width, height, regular, optimized, markdown, *, graphics=False):
    reference = Screen(width, height)
    current = Screen(width, height, graphics=graphics)
    frames = zip_longest(reference.frames(regular), current.frames(optimized))
    count = 0
    for count, (a, b) in enumerate(frames, start=1):
        if a is None or b is None:
            raise RuntimeError(f"Replays differ in frame count at {count}")
        for y, (left, right) in enumerate(zip(a.rows, b.rows)):
            if markdown and y == 0:
                left, right = fixed_header(a), fixed_header(b)
            if left != right:
                x = next(x for x, pair in enumerate(zip(left, right)) if pair[0] != pair[1])
                raise RuntimeError(f"Frame {count}, cell ({x}, {y}) expected {left[x]!r}, got {right[x]!r}")
    if count != 1101 or reference.scrolls:
        raise RuntimeError(f"Incomplete comparison or unexpected scrolling ({count=}, {reference.scrolls=})")
    print(f"  PASS {count:,} frames, {count * width * height:,} cells, "
          f"{current.scrolls:,} scrolls, {current.repeats:,} repeats "
          f"({current.graphic_repeats:,} graphics)", flush=True)
    return current.repeats
