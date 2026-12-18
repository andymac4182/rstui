# Benchmarking and profiling rstui

Measure the renderer, input handling, widget layout and two complete applications.

This is the **slow loop**. The fast loop is `cargo xtask ci` (see
[`docs/development.md`](development.md)) and it runs on every commit. Benchmarks
and profiling are kept out of that gate on purpose so it stays fast —
[ADR 0005](adr/0005-benchmarking-and-profiling-strategy.md). Reach for this loop
only when you touch a hot path.

## Frame budgets

Run the release checks on an idle machine from the repository root.

```sh
cargo xtask bench --check-frames
cargo xtask bench --alloc runtime/
cargo xtask bench --alloc --json runtime/
```

`--check-frames` exits nonzero if a workload exceeds **1 ms mean or p99**
or records **any allocation calls or allocated bytes** in its measurement
window. It runs four runtime workloads and two applications in separate
benchmark binaries using a **284×92** in-memory terminal (26,128 cells).
Chat runs twice, once per traffic pattern. Each workload defaults to
100 warmup frames and 1,000 measured frames. A millisecond per frame
corresponds to 1,000 fps. Keep this timing check separate from `xtask ci`
because other processes can affect tail latency.

### Full screen on macOS

A terminal reports character cells. On the test MacBook Pro (M1 Pro,
3456×2234 Retina panel), AppKit reported a 2056×1290-point usable desktop.
Menlo 12 measured about 7.22×13.97 points, giving an estimated 284×92
grid. Fonts, padding and window chrome change the actual dimensions.
Live applications take the entire terminal on entry and resize with it.
Enter full screen in the terminal before measuring its actual dimensions.

```sh
python3 scripts/bench-pty.py --size current --paced
python3 scripts/bench-pty.py --size 400x120 --runs 3
RSTUI_BENCH_SIZE=400x120 cargo xtask bench --check-frames
python3 scripts/bench-cpu.py
```

The POSIX Python driver drains an isolated truecolour PTY. Each complete
run verifies 1,101 synchronized updates including startup and warmup.
Numbers below are measured throughput through the terminal backend.
A terminal emulator still has to parse, rasterize and present those bytes.
Output throttling and the display refresh rate determine what reaches
the screen. In the live examples any key stops the finite benchmark.

The 2056×1290 VHS recording with Menlo 12 and padding reported **250×89**
via `stty size`. The middle grid is the larger AppKit estimate, and the
third represents a denser 48,000-cell screen. The table gives medians of
five unpaced runs per workload and grid on the final build.

| Unpaced PTY workload | 250×89 | 284×92 | 400×120 |
|---|---:|---:|---:|
| Chat, distributed | 13,651 fps | 7,099 fps | 8,248 fps |
| Chat, active room moves every frame | 2,583 fps | 1,725 fps | 1,245 fps |
| Chat, active room and a pinned room | 2,233 fps | 1,591 fps | 2,300 fps |
| Kitchen sink, scrolling Markdown | 2,055 fps | 1,402 fps | 635 fps |

Each reported PTY run used zero counted allocations and zero growth bytes
during 1,000 measured frames. At 284×92, the chat cases accepted 354,950,
86,230 and 79,550 simulated messages/s. The distributed test sends one
of every 5,000 messages to the active room. The `--hot` test forces
at least one active post per batch, shifting the 64-message transcript
every frame. `--split` pins `#general` alongside a busy `#team-9999` on
grids of at least 180 columns. Chat sends roughly 0.31 MB, 15.45 MB and
15.60 MB respectively, including warmup at 284×92. Scrolling Markdown
sends roughly 18.25 MB at 284×92 and 28.45 MB at 400×120.

These measurements vary considerably with host load and PTY drain speed.
The 400×120 Markdown case fell below 1,000 fps in the final run. An earlier
three-run median was 1,283 fps at that size. In a separate 284×92 trial
before adding pinning, pacing delivered medians of 999 fps for distributed
chat, 997 for busy chat and 999 for Markdown. At 250×89, the paced
Markdown median fell to 513 fps in one trial. A 1 ms timer is a target.

### Headless checks

Release builds on macOS arm64, Rust 1.95.0. Each pair shows mean / p99
in microseconds from `--check-frames` plus the explicit split check
(`target/release/examples/chat --check --split`). Application means cover
the complete playback interval. Their p99 measures per-frame work.

| Workload | 250×89 µs | 284×92 µs | 400×120 µs | Heap calls / growth bytes per frame |
|---|---:|---:|---:|---:|
| Idle | 100 / 137 | 111 / 173 | 169 / 188 | 0 / 0 |
| Selection and paging | 100 / 147 | 112 / 168 | 168 / 189 | 0 / 0 |
| Cached document | 86 / 122 | 101 / 160 | 165 / 220 | 0 / 0 |
| Mouse move | 99 / 144 | 111 / 170 | 169 / 221 | 0 / 0 |
| Kitchen sink, scrolling Markdown | 165 / 231 | 267 / 732 | 324 / 405 | 0 / 0 |
| Chat, distributed | 35 / 93 | 48 / 117 | 69 / 174 | 0 / 0 |
| Chat, busy room | 103 / 145 | 117 / 206 | 241 / 483 | 0 / 0 |
| Chat, two rooms | 120 / 179 | 138 / 326 | 201 / 261 | 0 / 0 |

The final run passed all 24 checks. In an earlier 250×89 run the selection
and document p99 were 1.21 ms and 1.22 ms. Three consecutive reruns
passed without changes to the threshold. A pass cannot guarantee a deadline
on every frame.

### Comparison with 4cca62c

In a separate comparison, five runs alternated the order of the original
and optimized engines at 284×92 before the addition of the pin shortcut. The original used the same example
drivers with a literal 1 ms interval and a full redraw in place of
`Frame::reuse_region`. Both builds processed the same inputs. The chat
application is new. These results compare the engines running that app.

| Median per workload | Distributed chat | Kitchen sink Markdown |
|---|---:|---:|
| In-memory fps, original → current | 8,455 → 23,528 | 4,279 → 5,359 |
| Unpaced PTY fps, original → current | 6,053 → 11,777 | 1,584 → 2,003 |
| PTY allocation calls/frame | 4.29 → 0 | 1,482.13 → 0 |
| Headless instructions/frame | 2,067,303 → 482,892 (−76.6%) | 4,085,107 → 3,365,544 (−17.6%) |
| Headless cycles/frame | 371,588 → 142,888 | 767,035 → 589,756 |

`scripts/bench-cpu.py` reads macOS `proc_pid_rusage` counters for the
child process at two explicit checkpoints, after warmup and after the last
frame. It reports the median of five runs. The counter window includes
the checkpoint handshake. This is the app process on an in-memory backend.
Use `--bin-dir` with a compatible release build to repeat a comparison.
A repeat on the final build measured 483,139 instructions per distributed
chat frame and 3,364,468 per Markdown frame. Instruction counts help distinguish
reductions in work from scheduling and CPU frequency changes.

The largest reduction in chat comes from avoiding a transcript redraw and
comparison while its key is unchanged. The forced scrolling case above
measures the cost when reusing the transcript is impossible. Other savings
come from streaming differences, row copies, precomputed labels, borrowing
cached lines and rendering only visible rows.

### Historical allocation baseline

The original runtime comparison below used a 160×48 grid. It is included
to explain the changes to the workloads. Use the full-screen results above
for throughput and CPU costs. See the [complete widget profile](component-performance.md)
for cold draws and the remaining allocation sites.

| Workload | What changes each frame | Original calls/frame | Current calls/frame |
|---|---|---:|---:|
| `runtime/frame/idle` | Redraw the same two panes | 721 | 0 |
| `runtime/frame/changed` | Move a visible selection and page through 500 rows | 722 | 0 |
| `runtime/frame/markdown` | Scroll a cached 120-section document | 3,843 | 0 |
| `runtime/input/mouse_move` | Advance the pointer before a harness redraw | 721 | 0 |
| Kitchen sink | Scroll Markdown with navigation, tabs and footer | 1,518 | 0 |
| Chat | Insert and evict 50 messages across 10,000 channels | New example | 0 |

The baseline used `4cca62c` on macOS arm64 with Rust 1.95.0 and the
same visible selection, paging and scrolling inputs. The old selection
benchmark had no highlight and could move off screen. The original
two-pane view rebuilt its inputs on each draw. The current view prepares
`ListItem`, `Text` and `Layout` in the model and borrows them with
`List::from_slice`, `Paragraph::from_text` and `Layout::areas`.
`runtime/frame/rebuild` is a control that retains the per-frame conversions
on the new engine. A test compares the two buffers across a page change.

The Markdown workloads retain a `MarkdownCache`. Use `line_count(width)`
when measuring a document. Calling `lines(width)` returns an owned copy.
Parsing new content, changing width, opening overlays, editing key bindings
and building the initial channel history can still allocate. For a cold
parse comparison run `cargo xtask bench --alloc widget/markdown/`.

`--alloc` enables the process-wide `rstui_devtools::alloc::CountingAllocator`.
Calls count successful `alloc` and `alloc_zeroed` operations. Bytes include
positive growth on `realloc`. Setup, warmup, sample storage and reporting
are excluded. The table gives per-iteration averages. With `--alloc --json`,
`allocs` and `bytes` are totals over `samples` and `p99_ns` is the
nearest-rank percentile. Plain `--json` retains the `xtask perf` schema.

### Terminal throughput and pacing

Build both examples once. The terminal modes use the current grid.

```sh
cargo build --release -p rstui-kitchen-sink --examples
target/release/examples/frame_rate --headless
target/release/examples/frame_rate --unpaced
target/release/examples/frame_rate
target/release/examples/chat --bench
target/release/examples/chat --unpaced
target/release/examples/chat --unpaced --hot
target/release/examples/chat --unpaced --split
target/release/examples/chat --check --split
target/release/examples/chat --paced
```

Unpaced terminal playback asks for a zero-duration poll each iteration.
The loop still reads input, updates the application, repaints, compares
cells, writes ANSI and flushes. A paced run requests 1 ms ticks. It gives
the CPU time to sleep between draws and limits terminal output. Ordinary
input can still trigger an immediate redraw. A busy terminal can fall behind.

FPS includes the time spent waiting. The reported p99 work time covers
the update and draw, including the backend flush. For chat the message rate
is the number of messages accepted during the measured frames divided by
elapsed time. Each update handles 50 messages and draws once. This is
local simulation with full history rings. Network, persistence and the
display's physical refresh rate are outside the test.

## Run it

Always go through the `xtask` wrapper: it forces a `--release` build (a debug
build reports meaningless numbers) and pins the same toolchain `xtask` ran with.
No extra `--` is needed — the cargo alias already supplies one.

```sh
cargo xtask bench
```

Runs every scenario.

```sh
cargo xtask bench buffer/diff
```

Keeps only scenarios whose name **contains** the argument as a substring, so
`buffer/diff` selects the whole `buffer/diff/*` family and `buffer/diff/full`
selects one. No match exits non-zero and tells you to use `--list`.

```sh
cargo xtask bench --list
```

Prints the scenario names, one per line, and exits.

```sh
cargo xtask bench --help
```

Prints usage (flags, env vars) and exits.

## Read the output

The header echoes the scenario count, iterations, warmup, and build profile,
then a fixed-width table:

```
scenario                                  min       median         mean          p99
```

- **min** — the fastest single measured iteration: the sample least polluted by
  scheduler noise. Each iteration is timed individually, so one hiccup inflates
  one sample, not the run. `min` is the most stable signal across machines and
  runs — **compare `min` run to run to spot a regression**.
- **median** — the middle sample, using the upper middle for even counts.
- **mean** — the arithmetic mean over every measured iteration.
- **p99** — the nearest-rank 99th percentile.

Units auto-scale per value (`ns` / `µs` / `ms` / `s`, two decimals).

This is a **deterministic timing aid, not a statistical benchmark**: no outlier
rejection, no confidence intervals, no regression database. It is enough to
eyeball an order-of-magnitude regression in a hot path; it is not a substitute
for a statistical harness when one is genuinely needed (ADR 0005 records that
escape hatch).

Use these variables to tune the scenario loop. Invalid iteration counts
fall back to the defaults. A malformed grid is an error. Finite application
examples always use 100 warmup and 1,000 measured frames.

| Variable | Default | Effect |
|---|---|---|
| `RSTUI_BENCH_SIZE` | `284x92` | Headless grid in columns × rows, minimum 80×24 and at most a million cells |
| `RSTUI_BENCH_ITERS` | `1000` | Measured iterations per scenario |
| `RSTUI_BENCH_WARMUP` | `100` | Untimed warmup iterations before measuring |

```sh
RSTUI_BENCH_ITERS=20000 cargo xtask bench buffer/diff/full
```

## Repeatable review: `cargo xtask perf` (ADR 0018)

`cargo xtask bench` prints a table you eyeball. `cargo xtask perf`
mechanises the comparison: it runs the benches in release, then diffs
the result against a checked-in machine baseline and prints a
per-scenario regression report.

```sh
cargo xtask perf            # diff current vs docs/perf-baseline.json
cargo xtask perf --save     # (re)write the baseline from this machine
cargo xtask perf --check    # exit non-zero if anything regressed
cargo xtask perf runtime/   # restrict to a scenario substring
```

The report column `status` is `ok` / `improved` / `REGRESSED` / `new`
/ `GONE`; a scenario whose `min` (the cleanest cross-run signal) moved
by more than `RSTUI_PERF_THRESHOLD` percent (default `10`) is flagged,
and `--check` turns that into a non-zero exit so a periodic review (or
a manual pre-merge check) can fail loudly. It is **deliberately not a
`cargo xtask ci` gate** (ADR 0005: timing is environment-sensitive;
gating on it makes CI flaky) — it is an on-demand instrument.

`docs/perf-baseline.json` is the machine record (the exact
`min`/`median`/`mean` ns `rstui-bench --json` emits, same format both
ways so it round-trips); regenerate it with `--save` on a quiet
machine after an intended perf change, and let the human narrative
live in `docs/perf-review.md` / `docs/perf-review-2.md` /
`docs/perf-review-3.md` (the historical 120 fps assessment), with
focused capacity studies alongside —
[`docs/perf-datatable-scale.md`](perf-datatable-scale.md) (how big a
`DataTable` goes: 1M rows render flat, ~110 B/cell is the real ceiling, sort
is the interactivity wall) and its companion
[`docs/datatable-optimization-roadmap.md`](datatable-optimization-roadmap.md)
(the prioritized lighter-weight / more-rows-&-columns plan + the
scrollbar/virtualization answers). For
*live*,
in-app introspection (per-phase CPU, allocations, FPS, input→frame
latency, a Chrome-DevTools-style overlay) see
[`docs/devtools.md`](devtools.md) — the `rstui-devtools` crate
(ADR 0018), the live counterpart to this offline loop.

## Baseline (indicative, not a gate)

A reference point so a future run has something concrete to diff against —
**not** a pass/fail threshold (ADR 0005 keeps benchmarking non-gating, and a
machine-relative number can never be a low-churn gate per ADR 0003). Trust the
*shape* (relative cost, order of magnitude), not the absolute µs: your
hardware will differ. `min` is the stable signal.

Captured on **Apple Silicon** (macOS, arm64), `--release`, default 1000
iters / 100 warmup, against the historical 160×48 frame. Set `RSTUI_BENCH_SIZE=160x48` to reproduce the grid.

| Scenario | `min` |
|---|---|
| `buffer/diff/identical` | ~12 µs |
| `buffer/diff/sparse` | ~12 µs |
| `buffer/diff/full` | ~14 µs |
| `buffer/diff/resized` | ~5.4 µs |
| `buffer/fill` | ~2.6 µs |
| `buffer/set_str` | ~3.3 µs |
| `buffer/clear_region` | ~0.63 µs |
| `layout/split/nested` | ~0.42 µs |

The headline: `buffer/diff` was ~40 µs (the dominant per-frame cost) until
`Buffer::diff` was rewritten to walk the two `cells` slices in lockstep and
recover each `Position` from its linear index, instead of synthesizing a
`Position` per cell and reparsing it through `index_of` (a `Rect::contains`
bounds re-check + multiply) **twice** per cell. That cut every shape ~3–8×
(`identical` 40→12 µs, `resized` 45→5.4 µs) with byte-identical output —
see `docs/perf-review.md`. The same `Position`↔`index_of` round trip drove
the bulk writers: `set_str`, `set_style`, `clear_region`, and `resize` were
rewritten to resolve **one** flat index per row (via `Buffer::row_slice_mut`
+ `Rect::rows`) and write through the contiguous row slice instead of an
`index_of` per cell — `clear_region` 3.9→0.63 µs (a `slice::fill` lowers to
a vectorized store loop), `set_str` 4.1→3.3 µs, byte-identical (CR-08/03/06/04,
see `docs/perf-review.md`). A full-frame `diff` still scans all 7 680 cells,
so it remains the per-frame hot path to watch. To refresh this
table after a deliberate change to a hot path, re-run on a quiet machine:

```sh
cargo xtask bench
```

and update the `min` column (round to two significant figures — finer
precision is noise).

### Refresh cadence

Refresh **opportunistically**, in the same slice that deliberately changes a
hot path the table covers (a `Buffer`/`Layout` change, a new scenario) — that
slice already has the numbers in hand and the diff explains the move.
Otherwise leave it static: it is *indicative, not a gate*, so a stale entry
costs nothing and a number that drifts on its own (machine, toolchain) is
noise, not signal. There is deliberately no scheduled refresh and no CI job
that regenerates it — that would be churn against a value ADR 0003 minimises.
If the table looks obviously wrong on a glance, re-run `cargo xtask bench`
and update it as its own one-line slice.

## The scenarios

The following eight core scenarios use the benchmark grid, by default
**284×92** (26,128 cells). Run `cargo xtask bench --list` for the full list.

| Scenario | What it measures |
|---|---|
| `buffer/diff/identical` | Idle steady-state redraw: two identical frames, zero changes, every cell still compared. |
| `buffer/diff/sparse` | Small update — one changed row (a status line or cursor blink). |
| `buffer/diff/full` | Full repaint or scroll: every cell differs. |
| `buffer/diff/resized` | Resize invalidation: areas differ, so the whole surface is re-emitted. |
| `buffer/fill` | Allocate and fill a fresh frame-sized grid. |
| `buffer/set_str` | Per-frame text stamping widgets pay: a styled line into every row. |
| `buffer/clear_region` | Opaque-overlay reclaim a modal/popup runs every visible frame. |
| `layout/split/nested` | Nested app layout solve: a header/body/footer split, then a sidebar/content/aside split of the body. |

## Add a scenario

Edit [`crates/rstui-bench/src/scenarios.rs`](../crates/rstui-bench/src/scenarios.rs):

1. Write `fn name(bench: &Bench) -> Stats`.
2. Do **all** allocation and setup *outside* `bench.run(...)`. Measure **only**
   the hot operation inside the closure — setup in the closure pollutes the
   timing.
3. Use **only** `rstui-core`'s public API. This crate is a consumer of the
   published surface, exactly like a downstream app; never reach into another
   crate's internals.
4. Add a `("name/with/slashes", fn)` row to the `SCENARIOS` registry. Keep the
   name unique and `/`-segmented so a prefix selects a family.

`cargo test -p rstui-bench` runs every scenario once (1 warmup-free iteration)
and asserts a sane summary, so the benches can't bit-rot even though they don't
gate CI.

## Profiling (CPU and memory)

Always profile a `--release` build, and raise `RSTUI_BENCH_ITERS` for a longer,
steadier sample. Build the binary once, then point a profiler at it with a
scenario filter so you profile only the path you care about:

```sh
cargo build --release -p rstui-bench
```

The binary is then `./target/release/rstui-bench`; pass it a scenario substring
filter the same way `cargo xtask bench` does.

Use `--alloc` to identify the scenarios worth profiling. Calling
`Buffer::diff` collects the changed cells into a vector. The ordinary
`Terminal::flush` path streams equal-sized changes straight to the backend.

### macOS

```sh
cargo install samply
cargo build --release -p rstui-bench
samply record ./target/release/rstui-bench buffer/diff
```

Apple Instruments, via either:

```sh
cargo instruments --release -p rstui-bench --template 'Time Profiler' -- buffer/diff
```

```sh
cargo build --release -p rstui-bench
xcrun xctrace record --template 'Time Profiler' --launch ./target/release/rstui-bench buffer/diff
```

`valgrind` does **not** work on macOS — this is part of why ADR 0005 chose a
dependency-free harness over `iai-callgrind` (which needs valgrind/callgrind).
For memory on macOS, lean on the allocation-count signal above and Instruments'
Allocations template.

### Linux

CPU, with `samply` or `cargo flamegraph`:

```sh
cargo install samply
cargo build --release -p rstui-bench
samply record ./target/release/rstui-bench buffer/diff
```

```sh
cargo install flamegraph
cargo flamegraph --release -p rstui-bench -- buffer/diff
```

Memory, with `valgrind`'s massif (allocation profile over time) or `heaptrack`:

```sh
cargo build --release -p rstui-bench
valgrind --tool=massif ./target/release/rstui-bench buffer/diff
```

```sh
cargo build --release -p rstui-bench
heaptrack ./target/release/rstui-bench buffer/diff
```

---

See [ADR 0005](adr/0005-benchmarking-and-profiling-strategy.md) for why this
harness is dependency-free and non-gating.
