# Benchmarking and profiling rstui

Measure the renderer, input handling, widget layout and complete applications.

This is the **slow loop**. The fast loop is `cargo xtask ci` (see
[`docs/development.md`](development.md)) and it runs on every commit. Benchmarks
and profiling are kept out of that gate on purpose so it stays fast —
[ADR 0005](adr/0005-benchmarking-and-profiling-strategy.md). Reach for this loop
only when you touch a hot path.

## Find a measurement

| I want to check | Where to start |
|---|---|
| Frame rate, pacing and CPU cost on a Mac | [400×120 results](#current-400120-results) and [running at the terminal's current size](#full-screen-on-macos) |
| What a user feels during a drag | [Input to handler and matching output](#current-input-latency), [continuous movement](#continuous-pointer-motion), [frame phases](#inspect-a-slow-gesture-in-the-event-loop), [dragging while resizing](#resizing-during-a-drag), [repairing timed appointments](#refreshing-timed-appointments) and [reordering 100,000 rows](#moving-a-column-in-a-large-table) |
| Processing input alongside incoming messages | [Simultaneous wakeups](#input-after-an-idle-wait), [a full queue](#queued-input-under-load) and [Mac readiness and CPU cost](#background-traffic-during-a-drag-on-macos) |
| Why a particular input was slow | [Compare repeats](#compare-several-runs-of-the-same-gesture), [find inputs over 1 ms](#inspect-every-input-over-1-ms), [inspect a report](#where-a-single-report-waited), [open the Events panel](devtools.md#inspect-individual-input-reports) or [measure the recorder](#recording-individual-drag-reports) |
| A busy terminal, slow reader or full output queue | [Direct and threaded writers](#input-while-the-terminal-is-blocked), [live traffic](#live-delivery-during-a-stalled-write) and [back-to-back drags](#picking-up-another-room-immediately-after-a-drop) |
| Chat with 10,000 channels | [Launch and memory](#startup-cost-for-10000-rooms), [scrolling and pinning](#scrolling-a-chat-pane-during-a-drag), [worker delivery during a drag](#dragging-while-a-worker-delivers-chat-messages) and [message order under sustained load](#sustained-chat-delivery) |
| Allocations, frame budgets and hit testing for each widget | [Component measurements](component-performance.md#400120-results-on-apple-m1-pro) and [pointer queries](component-performance.md#pointer-queries) |
| Time spent outside a view | [Input handling](#input-and-request-handling), [query updates](#live-query-dependencies) and [chart and table updates](#live-telemetry-with-a-linked-table) |

The current result tables give the tested revision. Later sections include
paired experiments at earlier revisions. Use their numbers to compare
specific changes within the same experiment.

## Frame budgets

Run the release checks on an idle machine from the repository root.

```sh
cargo xtask bench --check-frames
cargo xtask bench --check-input
cargo xtask bench --check-allocations
python3 scripts/components/run.py --check-frames
cargo xtask bench --alloc runtime/
cargo xtask bench --alloc --json runtime/
```

`--check-frames` fails on a mean of **1 ms or more**, a p99 above **1 ms**
or **any allocation, reallocation or free** in its measurement
window. It runs four runtime workloads and two applications in separate
benchmark binaries using a **400×120** in-memory terminal (48,000 cells).
Chat runs in five configurations on grids at least 180 columns wide.
Each workload defaults to
100 warmup frames and 1,000 measured frames. A millisecond per frame
corresponds to 1,000 fps. Keep this timing check separate from `xtask ci`
because other processes can affect tail latency.

Run `--check-input` on a quiet Unix host with Python 3 for
[latency through the input handler](#input-to-matching-screen-update).
It replays the in-process pointer and queued input benchmarks, then
checks live keys, press, drag, release and resizing over 400×120 PTYs.
It runs the synchronous and Tokio loops in turn. Each one samples 420
actions of each ordinary kind, then 2,000 moves at 1 kHz
per continuous drag. Each tracked PTY action must reach the reducer and
finish its input handlers within 1 ms at p99. This includes the waits
for the process to read input. The script checks the resulting cells
separately and reports latency through terminal output. It also rejects
heap activity in traced input batches. Find the raw observations in
`target/input/actions.csv`, `motion.csv`, `drawer.csv`, `table.csv`,
`calendar.csv` and `events.csv`. The matching
Tokio files use the prefix `async-`. Two more traces, `async-inbox.csv`
and `async-inbox-motion.csv`, cover dragging a channel while a worker
delivers messages. These paths follow `CARGO_TARGET_DIR`
when configured. Run `scripts/bench-input.py` directly
to set a separate output latency target with `--p99-ms`.

Run `--check-allocations` for the [widget audit](component-performance.md)
and [data examples](building-apps.md#verify-the-app). This check enforces
allocation budgets independently of machine speed. It runs widgets and
[pointer queries](component-performance.md#pointer-queries)
at demo dimensions and at 400×120, both with and without the shared
cache. To run only the large profiles use
`python3 scripts/components/run.py --full-screen --check`. The full suite
also checks [37 gallery scenarios](component-performance.md#composed-screens),
Git review, data-backed navigation, keyed lookups and incremental sorting.

To check every widget for both allocations and frame times with a
single release build, run

```sh
python3 scripts/components/run.py --check --check-frames --repeats 500
```

This starts six separate processes. The four allocation profiles
use 20 repeats apiece. They reject allocations, reallocations, heap growth and
deallocations during rendering, including complete terminal draws.
Two more processes apply the requested timing count (default 100)
at 400×120, once per cache mode. The detailed reports go to
`target/components-400x120-frames.csv` and
`target/components-400x120-cold-frames.csv`. With `--out` or `--summary`,
the second file adds `-cold` before the extension. Pass `--cold` to
select only the runs without a shared cache.

### Full screen on macOS

The live apps follow the terminal on entry and resize. Launch in full
screen and use `--size current` to measure the actual grid. For repeatable
comparisons, the headless, PTY and CPU drivers default to 400 columns
and 120 rows. Use `RSTUI_BENCH_SIZE=284x92` to compare with earlier
runs. Each Python driver's `--size` option takes precedence over this
environment variable. Use `current` only with the Python drivers.

```sh
python3 scripts/bench-pty.py --size current --paced
python3 scripts/bench-cpu.py --size current
python3 scripts/bench-pty.py --size 400x120 --only frame_rate --runs 5 --min-fps 1000
python3 scripts/bench-pty.py --size 250x89 --size 284x92 --size 400x120 --paced --csv runs.csv
python3 scripts/bench-cpu.py --size 250x89 --size 284x92 --size 400x120 --csv cpu.csv
python3 scripts/bench-cpu.py --terminal --size 400x120 --csv terminal-cpu.csv
RSTUI_BENCH_SIZE=400x120 cargo xtask bench --check-frames
```

Add `--verify-screen` to `bench-pty.py` to replay two extra runs per
workload, with and without terminal scroll regions. The check compares
the glyph and style of each cell at every frame, including the initial
draw. It validates and normalizes just the live digits in the Markdown
rate meter. The replay covers the one-cell characters and ANSI commands
used in these examples. It runs after the timing trials.

#### Current 400×120 results

We tested the release build on an Apple M1 Pro with macOS 27 arm64 and
Rust 1.100.1. The Rust code at `f5597cc` stayed unchanged through
`6e02773`, which adds optional Mac process sampling to the Python input
driver. The headless column is one run of each app in
`cargo xtask bench --check-frames`, including update and draw. The PTY
driver drains terminal output and includes polling, encoding and writes.
It measured 1,000 frames after 100 warmups per trial. The default PTY
columns are medians of seven trials. Column scrolling uses five trials
with [horizontal margins](#scrolling-inside-one-pane) enabled explicitly.
All 114 timed PTY trials reported zero allocations, reallocations and frees.

| Workload | Headless fps | Headless work p99 (µs) | Default PTY fps | Paced PTY fps | Column scroll fps |
|---|---:|---:|---:|---:|---:|
| Scrolling Markdown | 13,012 | 111.8 | 7,575.8 | 1,000.0 | 7,596.8 |
| Chat, distributed | 443,443 | 9.5 | 44,842.5 | 998.8 | 31,508.9 |
| Chat, busy room | 62,162 | 21.9 | 10,061.6 | 1,000.0 | 17,701.4 |
| Chat, two rooms | 55,841 | 60.7 | 5,459.7 | 996.6 | 19,895.4 |
| Chat, drag and pin | 33,292 | 99.2 | 6,006.1 | 970.8 | 7,864.4 |
| Chat, pin while scrolling | 23,615 | 108.5 | 3,934.5 | 984.3 | 5,089.3 |

Unpaced Markdown ranged from 6,579.9 to 8,530.4 fps with the default
terminal settings. Chat processes 50 simulated messages per frame.
Its distributed workload accepted a median 2,242,125 messages/s.
A separate replay matched all 6,606 updates with scrolling enabled and
disabled. That compares 317,088,000 cell positions including style
and accounts for the live digits in the Markdown rate meter.

The CPU columns below are per-frame medians from five more trials of
each mode. The last column counts total default unpaced PTY output over
the initial frame, warmup and timed frames.

| Workload | Headless instructions | Headless cycles | PTY instructions | PTY cycles | PTY bytes |
|---|---:|---:|---:|---:|---:|
| Scrolling Markdown | 714,661 | 238,026 | 1,254,142 | 302,533 | 1,997,553 |
| Chat, distributed | 20,158 | 5,243 | 73,541 | 25,588 | 165,178 |
| Chat, busy room | 139,260 | 51,376 | 856,770 | 227,468 | 1,882,783 |
| Chat, two rooms | 131,378 | 48,319 | 1,221,276 | 290,910 | 10,583,093 |
| Chat, drag and pin | 276,966 | 91,951 | 1,047,903 | 253,922 | 5,145,811 |
| Chat, pin while scrolling | 366,451 | 130,535 | 1,921,508 | 484,639 | 11,687,884 |

Use unpaced playback to measure maximum throughput. The paced examples
request a 1 ms tick and let the process sleep between frames. That reduces
idle CPU use and terminal traffic. Input can still wake the app immediately.
An event-driven app can disable ticks entirely while idle. A drained PTY
does not measure how quickly a terminal emulator paints the physical display.

```sh
python3 scripts/bench-pty.py --runs 7 --paced --min-fps 1000
python3 scripts/bench-pty.py --runs 5 --column-scroll --verify-screen --min-fps 1000
python3 scripts/bench-cpu.py --runs 5
python3 scripts/bench-cpu.py --terminal --runs 5
```

See the [widget timing report](component-performance.md#400120-results-on-apple-m1-pro)
for complete in-memory draws and individual render calls.

#### Earlier measurements across three grids

On 19 December 2026 the test MacBook Pro used an Apple M1 Pro, macOS
arm64 and Rust 1.95.0 in release mode. Its 3456×2234 Retina panel gave
a 2056×1290-point usable desktop. A VHS session at that size with Menlo
12 and padding reported 250×89 via `stty size`. The 284×92 grid uses the
AppKit estimate without padding. The dense 400×120 grid has 48,000 cells.

The POSIX driver drains a truecolour pseudo-terminal (PTY). Each run
verifies 1,101 synchronized updates including startup and 100 warmup
frames. All 120 runs recorded zero Rust allocation calls and zero growth
bytes in the 1,000 measured frames. The medians below use five trials.
The first three result columns show unpaced fps. The last two give paced
fps and total unpaced output in decimal MB including warmup at 400×120.

| PTY workload | 250×89 | 284×92 | 400×120 | Paced | MB |
|---|---:|---:|---:|---:|---:|
| Chat, distributed | 13,663 | 4,220 | 5,649 | 887.9 | 0.18 |
| Chat, busy room | 3,919 | 10,042 | 1,999 | 889.4 | 2.51 |
| Chat, two rooms | 1,265 | 1,149 | 3,258 | 998.7 | 11.01 |
| Scrolling Markdown | 3,843 | 2,692 | 2,250 | 914.3 | 2.08 |

All five unpaced 400×120 Markdown runs exceeded 1,000 fps. They ranged
from 1,796 to 2,774 fps. The screen scrolls up and down
every 32 updates, with embedded diagrams, navigation and a live FPS
header. At this size the previous revision (`522a628`) emitted 28.45 MB.
Reusing rows and scrolling terminal margins reduced that by about 93%.

Chat accepts 50 simulated messages per frame across 10,000 channels.
At 400×120 the median rates were 282,470, 99,930 and 162,875
messages/s respectively. The distributed workload sends one of every
5,000 messages to the active room. `--hot` shifts the transcript
every frame. Each channel holds 128 posts. The 400×120 screen shows 113
messages per visible room. `--split` also pins `#general` beside `#team-9999`.
Scheduling and PTY backpressure varied between trials. In particular,
two panes sometimes yielded more frames per second than one busy room
despite the greater byte count and instruction cost shown below. Use
the instruction counts to compare CPU work across these configurations.

These figures include the app, diff, ANSI encoding and PTY writes.
A real terminal also has to parse, rasterize and present those bytes.
The refresh rate of the display limits visible frames. Pacing targets
one redraw per millisecond to give the CPU time to sleep and to limit
output. Ordinary apps can wait for input, data or timers when idle.

### Sustained chat delivery

```sh
export RSTUI_BENCH_SIZE=400x120 RSTUI_CHECK_FRAMES=1
cargo run --release -p rstui-kitchen-sink --example chat -- --soak
cargo run --release -p rstui-kitchen-sink --example chat -- --soak --hot
cargo run --release -p rstui-kitchen-sink --example chat -- --soak --split
```

The [chat test](../crates/rstui-kitchen-sink/examples/chat/soak.rs) fills
all 10,000 rooms to capacity before warmup so every new message evicts
an old one. Each run then processes 100,000 updates of 50 simulated
messages and draws one 400×120 memory frame per update. A separate
round-robin cursor checks the destination, ID, author and text of each
delivery. The last pass checks all 1,280,000 retained IDs in order
and each room's unread count.
Every room must have received at least three full histories.

Each row is a separate release run at `6e02773`.

| Load | Minimum per room | Messages/s including live checks | Update and draw FPS | p99 |
|---|---:|---:|---:|---:|
| Distributed | 499 | 15,108,684 | 456,539 | 13.96 µs |
| Active room each frame | 489 | 2,434,296 | 53,456 | 52.25 µs |
| Pinned and active rooms | 489 | 2,755,167 | 61,091 | 34.12 µs |

All three runs on the M1 Pro counted zero allocations and zero growth
bytes across dispatch, draw and per-message checks after warmup.
Setup allocates the histories, an independent ID ring and timing storage.
Throughput includes the checks after each update. FPS and p99 time
just the update and draw. Both exclude the final history comparison. An earlier split-screen
run during compilation had a 1.75 ms p99. Run this check on a quiet
machine to limit scheduling delays.
These tests measure the local UI and simulation. To include terminal
encoding and backpressure, use the PTY tests above.

#### Startup cost for 10,000 rooms

The chat uses [`ChannelHistory`](building-apps.md#keep-a-separate-history-per-channel)
to reserve one value pool, one slot index and a head per channel. Values
are assigned in arrival order. The first 10,000 posts land together
instead of touching a separate page in each of 10,000 rings.
On the M1 Pro the example reserved 159,520,366 bytes in seven heap
allocations, including the channel list and input buffers. The soak test
also checks that the next 1,290,000 messages need no more heap calls.

For the following comparison, six pairs of fresh processes ran in
alternating order per mode. Each opened a 400×120 PTY without tracing
and received messages for one second following the first synchronized
frame. The table shows medians. Peak residency covers the entire process
through exit, including its terminal buffers.

| Delivery | History storage | Launch to first frame | Peak RSS | Minor page faults |
|---|---|---:|---:|---:|
| Ticks | Per-room rings | 34.93 ms | 161.69 MiB | 10,948 |
| Ticks | Shared pool | 7.68 ms | 12.55 MiB | 1,358 |
| Worker | Per-room rings | 27.29 ms | 162.05 MiB | 10,969 |
| Worker | Shared pool | 11.99 ms | 12.38 MiB | 1,400 |

Full histories still use the full reservation. The slot index costs
four bytes per retained post. In a separate full-history headless
comparison, median instructions per distributed frame changed from
26,397 to 26,479, while cycles fell from 13,295 to 8,145. In the busy
room, instructions changed from 480,504 to 484,193. The live tick
handler processes up to 256 messages per turn and carries the remaining
elapsed time forward so a delayed tick gives input another turn.

### Input to matching screen update

```sh
python3 scripts/bench-input.py --count 500 --csv target/inputs.csv
python3 scripts/bench-input.py --column-scroll --only chat --count 500
python3 scripts/bench-input.py --only board --count 500 --p99-ms 4
python3 scripts/bench-input.py --only pin --stages --count 500 --p99-update-ms 1
```

This opens the [reader](../crates/rstui/examples/reader.rs),
[chat](../crates/rstui-kitchen-sink/examples/chat/main.rs) and
[gallery](../crates/rstui-kitchen-sink/examples/board_input.rs) in separate
400×120 PTYs. The reader scrolls a 10,000-task Markdown list and reverses every
32 events. The `markdown` case sends arrow keys and the [wheel case](#mouse-wheel-and-batched-vertical-scrolling)
sends SGR wheel events. Chat pins a room, searches 10,000 channels, edits a draft in the
last channel while traffic continues, then checks that the submitted
message appears in the transcript.

The `pin` case presses a room, moves the preview over the transcript,
crosses the pin target, drops the room and clicks another one. The
driver checks the exact location and contents of both panes and checks
that traffic continues. The click includes both press and release.
For repeatable throughput comparisons, chat playback with `--pin`
applies this five-frame sequence repeatedly while delivering 50 posts
per frame. For terminal playback use at least 180×9. The headless driver needs
at least 180×24.

To move the label across scrolling messages, choose `--pin-hot` in
place of `--pin`. Each batch still delivers 50 posts. The last post
goes to the active room. It forces the transcript to scroll even while
the drag label covers part of the message history. Both scenarios run
in the wide-screen frame checks.

```sh
cargo run --release -p rstui-kitchen-sink --example chat -- --check --pin-hot
python3 scripts/bench-pty.py --size 400x120 --column-scroll --only chat --verify-screen
```

Chat saves the 24 cells under the label. When it copies an old message
window, it restores the intersection with the label at the new row.
A label over the divider can cover messages that move by different
amounts. The [chat tests](../crates/rstui-kitchen-sink/examples/chat/tests.rs)
check both panes against fresh repaints, even when an entire screen of
posts arrives between draws.

Four alternating pairs on the M1 Pro measured 620,128 → 569,002
instructions per `--pin-hot` frame in memory (−8.2%) and 2,945,082 →
2,895,922 through the PTY (−1.7%). Median cycles fell by 9.5% and
4.6% respectively. Instructions in ordinary `--pin` changed by less
than 0.3% on either path.

On the Kanban board the driver picks up a card, moves it within a column,
crosses into another column, sends 32 motion reports in one write and
releases. Each transfer reverses the last one. The driver checks the exact
row and column of the moving title, the active drop target and the card's
final position. The burst measures time to the **last** reported position.
An earlier repaint or a tick can't satisfy the check.

The [gallery cases](../scripts/gallery_input.py) move a calendar appointment
in day, week, month and agenda views, reorder a grid column with its data
and resize a column or the settings drawer. The driver waits for a changed
grip on press, the preview at the target and the committed location after
release. It then cancels another move with Escape and checks the original
grip and the removal of the preview. These checks run against completed
terminal frames, including style changes. They also cover the first
open and the cancelled drag when checking allocations.

Run `python3 scripts/bench-input.py --only week --count 420 --check-allocations --p99-update-ms 1`
to check one path. Use `--csv target/week.csv` to inspect the individual
`week_press_update`, `week_move_update` and `week_drop_update` observations
beside the full transport latency.

After 20 warmup rounds, each timed sample starts just before writing the
key, mouse report or burst. Each read is timestamped before parsing.
The driver decodes synchronized frames until the expected change appears
and uses the timestamp of that read. The next input waits for the match.
The CSV retains every sample in nanoseconds.
New builds record each report as well as the end of a batch. With
`--bin-dir`, older builds can omit the individual timestamps when
comparing revisions. The allocation check always requires all counters. The report gives the median,
nearest-rank p95 and p99, and maximum for each action. An optional
`--p99-ms` bound applies to every action separately. Use `--only` to
select `markdown`, `chat`, `pin`, `board`, `day`, `week`, `month`, `agenda`,
`column`, `divider` or `drawer`. To compare revisions, put the
prebuilt executables together and pass their directory to `--bin-dir`.

The result includes scheduling, input polling, application work, ANSI
encoding, PTY writes and delivery to the reader process. It excludes
painting by a graphical terminal and display refresh. On the M1 Pro a sample
of 420 keys with default margins gave 0.215 ms median and 1.418 ms p99
for Markdown, 0.244 ms median and 1.710 ms p99 for chat. Memory pressure
can increase individual delays to tens of milliseconds. Check the
distribution alongside [frame budgets](#frame-budgets).

#### CPU cost of a continuous drag

```sh
python3 scripts/bench-input.py --async --only board --drag-hz 1000 \
  --count 2000 --cpu --check-allocations --summary --csv target/drag.csv
```

On macOS, `--cpu` with `--csv` adds a `.cpu.json` file alongside the trace.
The file includes both requested and measured input rates. The driver samples
the child process with `proc_pid_rusage` just before the first motion,
then after PTY reads following release. The replay selects the read
that completed the verified drop. Its timestamp is taken before querying
the counters. Sampling can affect scheduling, so keep a separate timing
run without `--cpu` when comparing close results.

The totals include all application threads during that interval, including
inbox workers, ticks and terminal writes. They exclude startup, the press
and the Python driver. Bytes include everything in the matching read,
even when several frames arrived together. Instructions and cycles per
report divide by all motions **plus the release**. Compare the reported
number of painted positions, actual send rate and terminal bytes too.
A slower reader can combine many moves in one repaint. Check the event
and presentation distributions alongside the CPU numbers.

##### CPU activity between pointer writes

If a drag has a long update tail, repeat it on macOS with
`--cpu-intervals`. This implies `--cpu` and requires a CSV path.
Run it once without the flag to see how much the sampling itself
changes the write gaps and update times.

```sh
python3 scripts/bench-input.py --async --only divider --drag-hz 1000 \
  --count 2000 --check-allocations --summary --cpu-intervals --csv target/resize.csv
```

In `target/resize.cpu.json`, each workload has an `intervals` array.
Match `report` to the one-based sample of `divider_stream_event_update`
in the latency CSV. The final entry is the release. Its update time
comes from `divider_stream_drop_event_update`.

| Fields | Interpretation |
|---|---|
| `write_offset_ns`, `update_ns` | Time of this write relative to the first motion and delay from this write through its own handler. A coalesced report keeps its own update time. |
| `gap_ns` | Time until the next write, or from release until the read with the verified drop. |
| `sample_from_ns`, `sample_to_ns` | Counter sample midpoints relative to this write. Sampling starts just before a write, so the first offset is normally negative. |
| `start_read_ns`, `end_read_ns` | Wall time around the two counter reads. A large value means the sample timing is uncertain. |
| `user_ns`, `system_ns`, `instructions`, `cycles`, `pageins` | Changes in the child process counters between those samples. CPU time uses the Mach timebase of the host. |

If an update crosses several intervals, look at the intervals that
fall entirely inside its wait. A gap with little CPU time can indicate
blocking or a scheduling delay. A gap with substantial activity can
include drawing a previous frame or running another thread. The total
can exceed one core's elapsed time. These counters cannot assign CPU
time to an individual handler. Use the
[per-event trace](#where-a-single-report-waited) to locate the delay.

On the M1 Pro we repeated the command above eight times per
configuration, rotating the order. Each run delivered 2,000 motions at
a requested 1 kHz and verified the drop with zero heap calls during
input. Times below are medians of the eight motion p99s.

| Output | CPU sampling | Update p99 (µs) | PTY p99 (µs) | Moves over 1 ms through update |
|---|---|---:|---:|---:|
| Direct | Off | 81.6 | 212.5 | 1 / 16,000 |
| Direct | Each write | 281.3 | 819.0 | 75 / 16,000 |
| Worker, one slot | Each write | 95.8 | 261.5 | 48 / 16,000 |
| Worker, one slot, coalescing | Each write | 74.7 | 220.5 | 4 / 16,000 |

The unsampled direct runs all stayed below 128 µs p99. One sampled
worker run hit 4.46 ms p99. Its slowest motion took 13.57 ms through
update. Twelve whole intervals within that delay spanned 12.00 ms by
sample midpoint. The process used only 57 µs of CPU during those
intervals. The longest counter read in the same run took 2.27 ms.
The sender and the app can both be delayed. Keep unsampled runs as
the latency check and use sampling to investigate individual stalls.

##### Rechecking the individual drag workloads

In a [separate set of 24 runs](cpu-motion.csv), the async-enabled
gallery replayed 2,000 moves and a release at 1 kHz per run on the
M1 Pro. Agenda and drawer used the sync loop. Column, divider, day and
week used Tokio. Each gesture ran twice with direct output, once with
a writer and once with a coalescing writer. Each run verified the
resulting positions and release, and recorded zero heap operations
during input. The time between writes includes idle time. CPU per
report uses the total process time across all threads from the first
motion through the matching release output divided by 2,001.

| Gesture | Range of motion p99 (µs) | Range of mean CPU/report (µs) | Moves over 1 ms |
|---|---:|---:|---:|
| Agenda | 48.4–100.1 | 28.8–47.4 | 1 |
| Move a column | 77.7–198.8 | 38.5–47.2 | 3 |
| Resize a column | 59.0–116.7 | 48.1–78.3 | 4 |
| Drawer | 53.2–126.8 | 76.4–108.2 | 4 |
| Day | 66.1–133.5 | 53.8–76.8 | 1 |
| Week | 66.6–78.1 | 38.5–39.4 | 0 |

Only three of the [13 slow motions](cpu-slow-moves.csv) enclosed a
complete CPU sampling interval. In the 3.04 ms resize update at report
1,998, the counters did not advance over two intervals covering 2.00 ms.
A 2.32 ms column move included a 1.00 ms interval with 15.1 µs of
measured process CPU time. This points to time spent waiting, which
can include scheduling and I/O. It does not isolate a particular cause.
Rows with `whole_intervals` equal to zero have no CPU observation
fully inside that wait. The `system_swap` columns cover the entire
machine. Only `pageins` refers to the app. These replays used
`--cpu-intervals` and are separate from the unsampled input checks.

#### Async input on macOS

Run the [continuous drag](#cpu-cost-of-a-continuous-drag) with
`RSTUI_KQUEUE_INPUT=0` and again with the default kqueue worker to
compare the two [Unix readiness paths](adr/0011-async-event-loop.md#terminal-readiness).
Use `--inbox` instead of `--only board` for a drag while chat receives
50,000 messages per second.

Here are the medians of five paired 400×120 runs on the M1 Pro with
`--async`, direct output and the CPU counters enabled. Each pair used
the same executable. The first run in a pair alternated between drivers.
The board and inbox cases sent 1,600 moves at 1 kHz and 6,400 at 8 kHz.
The p99 columns include every motion through its own handler. The
paint count shows the subset with distinct visible feedback.

| Workload | Reader | Instructions/report | Cycles/report | Painted moves | Update p99 (µs) |
|---|---|---:|---:|---:|---:|
| Board 1 kHz | poll | 419,894 | 148,367 | 1,600 | 66.3 |
| Board 1 kHz | kqueue | 398,044 | 146,740 | 1,600 | 73.8 |
| Inbox 1 kHz | poll | 351,785 | 209,803 | 1,600 | 86.4 |
| Inbox 1 kHz | kqueue | 328,464 | 157,792 | 1,600 | 63.0 |
| Board 8 kHz | poll | 416,551 | 130,910 | 6,397 | 53.8 |
| Board 8 kHz | kqueue | 393,832 | 123,006 | 6,387 | 60.4 |
| Inbox 8 kHz | poll | 170,915 | 103,200 | 6,372 | 65.4 |
| Inbox 8 kHz | kqueue | 147,204 | 75,042 | 6,386 | 56.0 |

Both readers handled all the reports with no measured Rust heap
activity. The kqueue reader used fewer CPU instructions in all four
workloads. Inbox latency improved while board p99 increased by 6–8 µs
in these runs. Repeat the comparison under the load your app sees.
The full-screen check runs without CPU sampling. On this Mac, a day
drag reached 1.36 ms update p99 on one attempt, including 1.31 ms in
previous output. A retry had a 9.74 ms p99 for pin motion, with 9.70 ms
in earlier output. A complete direct-output rerun passed with a worst
action p99 of 375 µs. Keep failed traces when comparing revisions.
A blocked terminal can delay even a very short input handler.

#### Background traffic during a drag on macOS

An empty input check on macOS now stays valid across background
wakeups until kqueue reports readiness, the reader closes or an Escape
deadline expires. The [Mac reader](adr/0011-async-event-loop.md#terminal-readiness)
still checks for queued input when it starts and after delivering a
report. If a single write spans multiple reads, it polls again until the
decoder has a complete event or the descriptor is empty.

To measure this together with [input priority after an idle wait](#input-after-an-idle-wait),
run the following, then add `--column-scroll`, then add both
`--output-thread --coalesce-output` to the column case.

```sh
python3 scripts/bench-input.py --inbox --drag-hz 1000 --count 2000 \
  --cpu --check-allocations --summary
```

Each row gives medians from six alternating pairs against `e149194` on
the M1 Pro. Chat received about 50,000 posts/s across 10,000 rooms.
The process counters include the producer, terminal output and release.
Times are p99 microseconds from writing a motion through its handler
or through reading the matching PTY output. Each cell shows the earlier
result followed by the new one.

| Output | Instructions/report | Update p99 (µs) | PTY p99 (µs) | Updates over 1 ms per 12,000 |
|---|---:|---:|---:|---:|
| Direct | 305,474 → 264,146 | 92.5 → 71.3 | 176 → 131 | 5 → 12 |
| Column scroll | 276,965 → 235,945 | 83.9 → 80.4 | 140 → 130 | 6 → 16 |
| Column scroll and coalescing | 316,269 → 289,573 | 82.9 → 67.4 | 151 → 138.5 | 33 → 27 |

Changing only the scheduling rule in an earlier trial increased the
direct median from 304,755 to 315,636 instructions/report. Reusing an
empty check removed that cost. On the final paired run all 72,000
motions and 36 releases reached their handlers, both versions used
zero heap operations and every post was received or accounted for in
the queue. All 36 releases reached handler completion within 40 µs. The results
still include long delays. One coalesced run reached 2.18 ms motion
p99 and a 39.37 ms maximum, including 39.37 ms before dispatch and
1.08 µs in that handler. Pickup includes transport and scheduling.
The elapsed intervals cannot identify which thread was running.

#### Current input latency

[All input timings by action](input-latency.csv) compare three output modes
on the M1 Pro. The app code is identical to `6e02773`. The final
runs use [the updated test controller](#input-after-an-idle-wait)
from `a00fc15`. Each run passed the screen checks and recorded zero
Rust heap operations during traced input. Timing starts at the PTY
write, including waits for the app to be scheduled and read the input.
We measure through handler completion and separately through receipt
of the bytes that produce the verified result. The display can take
longer to present that frame.

| Output | Timed reports | Reports over 1 ms | Highest event p99 (µs) | Longest event (ms) |
|---|---:|---:|---:|---:|
| Direct | 96,617 | 215 | 5,512.5 | 15.99 |
| Worker | 100,817 | 345 | 9,356.0 | 27.89 |
| Worker with coalescing | 111,317 | 152 | 4,072.0 | 10.99 |

The totals exclude duplicate latest-position observations. Each worker
suite adds 4,200 reports during deliberate pauses in PTY reads. The
coalescing suite adds a further 10,500 reports with active chat traffic.
These include 3,600 reports from back-to-back drags and 3,900 with
a keyboard shortcut between gestures. The highest p99 covers all
actions, including releases and resize groups with fewer than 100 samples.

**All three writers missed the 1 ms timing check on some actions.**
Of 402 action and writer combinations, ten exceeded 1 ms at p99
through individual handlers. One more missed the batch limit on a
shortcut between two drags. The table lists every miss.

| Writer | Trace | Action | Event p99 (µs) | Batch p99 (µs) |
|---|---|---|---:|---:|
| Direct | `async-drawer.csv` | `drawer_stream` | 3,748.8 | 3,749.2 |
| Direct | `async-motion.csv` | `pin_stream` | 1,083.3 | 1,087.0 |
| Direct | `calendar.csv` | `month_stream` | 5,512.5 | 5,513.3 |
| Worker | `async-calendar.csv` | `month_stream` | 9,356.0 | 9,751.1 |
| Worker | `async-motion.csv` | `pin_stream` | 3,722.4 | 3,722.8 |
| Worker | `async-table.csv` | `column_stream` | 1,531.0 | 1,531.8 |
| Worker | `motion.csv` | `pin_stream` | 2,002.2 | 2,073.7 |
| Worker | `table.csv` | `divider_stream` | 7,889.0 | 7,891.7 |
| Worker with coalescing | `coalesced-backpressure-key.csv` | `pin_key_regrab` | 936.9 | 1,336.6 |
| Worker with coalescing | `coalesced-calendar.csv` | `agenda_stream` | 1,509.1 | 1,509.3 |
| Worker with coalescing | `coalesced-motion.csv` | `pin_stream` | 4,072.0 | 5,899.2 |

Of 308,751 timed reports, [712 took over 1 ms](input-late.csv).
The longest part of the wait was prior work for 357, input pickup for
202, earlier inputs in the batch for 147 and the handler itself for six.
The intervals measure elapsed time and include scheduling delays.
The slowest month drag spent 27.87 ms overlapping the preceding
frame and 1.42 µs in its own handler.

The tables above use the last complete run of each output mode.
[Earlier runs on this Rust build and isolated repeats](input-repeats.csv)
are listed separately. The second worker invocation also caught a
[64-byte allocation in the separate idle test controller](#input-after-an-idle-wait).
The three latest invocations use the corrected controller. The
application, event loop and PTY driver are unchanged.

During the first direct run, 27 of 2,000 async drawer moves took over 1 ms, all within reports 1,071–1,112.
The p99 motion took 1,610 µs before dispatch and 2.1 µs in the handler.
In eight more isolated runs at 1 kHz, update p99 ranged from
50.5 to 403.7 µs with a median of 86.8 µs.
Timing results can change under load even when the event order,
heap counters and final screen are correct.

| Other runs on this build | Timed reports | Reports over 1 ms | Highest p99 in | p99 (µs) |
|---|---:|---:|---|---:|
| Direct, first run | 96,617 | 72 | `async-drawer.csv`, `drawer_stream` | 1,612.1 |
| Async drawer, eight isolated runs | 16,008 | 9 | `checkdrawer182-2.csv`, `drawer_stream` | 403.7 |
| Direct, second run | 96,617 | 300 | `async-table.csv`, `divider_stream` | 14,788.7 |
| Async divider, rotating output and sampling | 64,032 | 128 | `load183-7-worker.csv`, `divider_stream` | 4,457.8 |
| Direct, third run | 96,617 | 230 | `async-drawer.csv`, `drawer_stream` | 12,393.9 |
| Worker, first run | 100,817 | 103 | `async-table.csv`, `divider_stream` | 2,095.2 |
| Coalescing, first run | 111,317 | 86 | `coalesced-async-calendar.csv`, `agenda_stream` | 1,164.5 |
| Direct, fourth run | 96,617 | 245 | `calendar.csv`, `agenda_stream` | 4,031.4 |
| Worker, second run | 100,817 | 204 | `calendar.csv`, `agenda_stream` | 7,348.5 |

The [comparison of complete runs](input-pooled.csv) pools all raw
samples of the same action and writer across all attempts, including
the last runs above. It excludes the separate drawer and divider
experiments. Run numbers start at 1 for each writer, with earlier
runs listed above and the current run last. Of 1,008,170 timed reports,
1,952 took more than 1 ms. Eight of 402 action and writer combinations
missed the pooled p99 target. Twenty missed it in at least one run.
The final columns give the highest event p99 in each comparison. Use the
[repeat reporter](#compare-several-runs-of-the-same-gesture) to
compare your own runs.

| Writer | Runs | Reports | Over 1 ms | Pooled misses | Missed at least once | Pooled p99 (µs) | Single-run p99 (µs) |
|---|---:|---:|---:|---:|---:|---:|---:|
| Direct | 5 | 483,085 | 1,062 | 2 / 127 | 9 / 127 | 4,682.6 | 14,788.7 |
| Worker | 3 | 302,451 | 652 | 5 / 133 | 7 / 133 | 2,990.5 | 9,356.0 |
| Worker with coalescing | 2 | 222,634 | 238 | 1 / 142 | 4 / 142 | 3,063.5 | 4,072.0 |

The following cells give **median / p99 in microseconds**. Continuous
moves were scheduled at 1 kHz. The inbox row uses Tokio and received
49,991 posts/s with direct writes. Other rows here use
the synchronous event loop. The output worker permits one frame in
flight for all rows in this comparison. The last two columns show what
happens when motion handling continues while that slot is busy. Look for
`coalesced-` in the trace column for those runs.

| Input | Reports per mode | Direct update | Direct PTY | Worker update | Worker PTY | Coalesced update | Coalesced PTY |
|---|---:|---:|---:|---:|---:|---:|---:|
| Kanban move | 2,000 | 20.6 / 72.8 | 60.0 / 174.0 | 15.9 / 873.7 | 66.0 / 2,649.0 | 15.1 / 49.3 | 60.0 / 128.0 |
| Kanban release | 420 | 8.2 / 70.4 | 60.0 / 298.0 | 18.3 / 47.3 | 94.0 / 228.0 | 9.6 / 39.5 | 68.0 / 126.0 |
| Pin a channel, move | 2,000 | 16.0 / 87.7 | 44.0 / 258.0 | 19.6 / 2,002.2 | 64.0 / 4,221.0 | 17.3 / 4,072.0 | 52.0 / 15,244.0 |
| Pin a channel, release | 420 | 9.6 / 40.4 | 119.0 / 184.0 | 18.9 / 45.6 | 142.0 / 232.0 | 12.7 / 52.1 | 134.0 / 758.0 |
| Move a table column | 2,000 | 28.3 / 96.5 | 69.0 / 297.0 | 17.8 / 99.5 | 68.0 / 313.0 | 21.5 / 56.9 | 64.0 / 146.0 |
| Resize a column | 2,000 | 28.1 / 58.8 | 79.5 / 199.0 | 20.4 / 7,889.0 | 108.0 / 27,131.0 | 23.4 / 56.5 | 89.0 / 209.0 |
| Move a day appointment | 2,000 | 24.6 / 572.3 | 132.0 / 1,705.0 | 18.7 / 70.1 | 121.0 / 313.0 | 13.9 / 51.3 | 99.0 / 223.0 |
| Resize a drawer | 2,000 | 29.9 / 67.4 | 137.0 / 351.0 | 31.2 / 96.4 | 159.0 / 641.0 | 14.1 / 50.2 | 133.0 / 422.0 |
| Arrow keys in Markdown | 420 | 8.4 / 49.5 | 83.5 / 228.0 | 15.9 / 46.5 | 110.0 / 196.0 | 13.8 / 117.6 | 125.0 / 411.0 |
| Mouse wheel in Markdown | 420 | 8.1 / 36.3 | 90.0 / 192.0 | 19.4 / 49.8 | 149.0 / 235.0 | 22.4 / 40.3 | 114.0 / 236.0 |
| Channel move with live inbox | 2,000 | 26.9 / 60.7 | 53.0 / 107.0 | 35.3 / 111.5 | 64.0 / 202.0 | 34.5 / 60.7 | 60.0 / 117.0 |

In the separate [blocked drag test](#continued-motion-while-the-terminal-is-blocked)
the writer permitted nine outstanding frames. Event p99 across each
900-report series was 58.9 µs in the
synchronous runtime and 148.0 µs with
Tokio. In the [single-slot drop replay](#finishing-the-drop-during-the-pause),
a press, eight motions and a release occurred during the 12 ms pause.
Across 1,000 reports per runtime, handler p99 was 50.2 µs
and 59.7 µs respectively. The PTY still
had to resume reading. The p99 from the final release to the matching
output was 5.38 and 5.41 ms.

While [live chat delivery continued](#live-delivery-during-a-stalled-write),
the same 12 ms pause yielded handler p99s of 59.8 µs
with a synchronous timer, 73.5 µs with a Tokio
timer and 85.2 µs with an independent inbox sender.

In the [back-to-back drag replay](#picking-up-another-room-immediately-after-a-drop),
the second grab occurred one millisecond after release. With the reader
paused for 18 ms, p99 across all 1,200 reports in each replay was
50.7 µs with the synchronous timer,
83.9 µs with the Tokio timer and
72.4 µs with the inbox sender.

Adding [a key between the two gestures](#switching-channels-between-drags)
gave event p99 of 936.9, 91.0
and 87.3 µs respectively across 1,300 reports each.

Timing budgets depend on the host. In a separate stress run during a
workspace build, 1 kHz drags with live inbox traffic reached **19.2 ms**
event p99. An earlier loaded month-calendar run reached **37.9 ms**,
including 36.7 ms overlapping the previous terminal output. The raw
trace retains these stalls, including events whose motion was later
superseded. At the earlier regrab change, a separate threaded timer run at 1 kHz
had 39 late updates across seven gaps during the preceding tick's
logic. Event p99 was 4.59 ms, the worst event 13.16 ms. The trace
cannot separate time executing the reducer from time descheduled.
See [the per-event breakdown](#where-a-single-report-waited)
and [the replay commands](#compare-input-traces).

#### Compare input traces

```sh
cargo xtask bench --check-input
cargo xtask bench --check-input --output-thread
python3 scripts/input_report.py --csv target/input-latency.csv \
  target/input/*.csv target/input-threaded/*.csv
```

To replay every workload with one output slot and coalescing, use
`cargo xtask bench --check-input --output-thread --coalesce-output`.
This third run stores its files in `target/input-coalesced/`. Include
`target/input-coalesced/*.csv` in the reporter command above. These
traces carry the `coalesced-` prefix and the output column still
says `thread` because submit ends at the worker handoff.

The single-slot check includes a press, eight moves and a drop
while output is blocked. It repeats the test with a live timer on both
runtimes and an independent message producer on Tokio. Its limits apply to each report through
the handler, including superseded moves, and to the last handler in
a batch. It still waits for the matching terminal output. The limit
does not apply to the time spent waiting for a deliberately paused
reader to resume.

Each check saves its own summary next to the raw trace directory.

| Writer | Summary under the Cargo target directory |
|---|---|
| Direct | `input-summary.csv` |
| Threaded | `input-threaded-summary.csv` |
| Coalescing | `input-coalesced-summary.csv` |

The last lines show the total reports, how many took over 1 ms
and which action had the largest per-event p99. The totals include
every superseded motion and count each release once. Rows ending in
`_stream_latest` are subsets of those moves and stay in the CSV for
comparison. Complete replays that miss the timing limit still
contribute to the report and fail the command. An interrupted run
leaves the previous summary in place and prints a warning. To combine
successful checks, pass their raw traces to the script as shown above.

The [reporter](../scripts/input_report.py) checks each input file
and writes one row per action and source trace. Run it without
`--csv` to read a timing summary in the terminal. The raw traces
remain available for analysis. Store the compact file outside the
input directories to keep it out of the next replay.

* **Event times** run from the PTY write through each handler, including
  motions superseded before repaint. **Batch p99** ends after the final
  handler. A multi-report press or burst can contribute several event
  times and just one batch time.
* **PTY times** end at the read that supplied matching output. For
  streaming motion, several samples can share a frame. Use the
  `_stream_latest` row to see just the latest report of each painted
  motion. Exclude these duplicate rows when counting input events.
* The four `at_p99` columns describe one actual event at its 99th
  percentile. They split elapsed time across prior work, earlier
  events in this batch, input pickup and the handler. They add up
  to that event's delay. Empty fields mean the trace lacked the
  corresponding measurement. The source name identifies the replay
  and the `async-` prefix denotes the Tokio runs from xtask.
* The `output` column distinguishes a direct flush from submission to
  the output thread. Both modes use the same PTY read boundary.
  The full replay has [extra cases for a slow terminal](#input-while-the-terminal-is-blocked)
  with the thread enabled.

#### Compare several runs of the same gesture

A single timing check can miss long waits that occur intermittently.
Save each replay in its own directory with the same filenames.

```sh
for trial in 1 2 3; do
  python3 scripts/bench-input.py --only divider --async --drag-hz 1000 \
    --count 2000 --check-allocations --summary \
    --csv "target/resize-$trial/async-divider.csv" || exit 1
done
python3 scripts/input_repeats.py --csv target/resize-runs.csv \
  target/resize-1 target/resize-2 target/resize-3
```

The [repeat report](../scripts/input_repeats.py) pools the raw timings
for each action. It gives median, p95, p99, p99.9 (`p999_us`), maximum
and the count over 1 ms separately for events, batches and PTY reads.
`event_worst_p99_us` is the highest individual run p99 through handler
completion. `event_worst_run` identifies the run by position in the
command, starting at 1. `event_runs_over_1ms_p99` counts how many runs
missed that limit. A pooled p99 can fall below 1 ms even if an individual
run failed. Keep the original timing checks and inspect both numbers.

You can pass copies of entire `target/input` directories. Use the same
build, drag frequency, writer settings and workloads for each directory.
The script checks trace names, writer type, action sets and sample counts.
Painted positions (`_stream_latest`) can vary in number. The report
includes them separately and counts each motion once in the event total.
Use `--trace async-table.csv` to select one filename, or repeat that
option to compare a subset. Keep the result outside the input directories.

#### Inspect every input over 1 ms

For each writer, `cargo xtask bench --check-input` also produces a
`-late.csv` file next to its `-summary.csv`. One line represents one
report whose handler finished more than 1 ms after the PTY write.
A header with no data rows means no measured event crossed that
threshold. This includes superseded reports and releases without
double counting the `_stream_latest` rows. A per-action p99 can pass
even when a particular drop or key press missed its deadline.

To combine traces, supply both paths. Keep them outside the directories
with the raw data.

```sh
python3 scripts/input_report.py --csv target/latency.csv \
  --late-csv target/late.csv target/input/*.csv \
  target/input-threaded/*.csv target/input-coalesced/*.csv
```

Use `trace`, `action` and the one-based `event` to find the same
`<action>_event_update` in the raw file. The `sample` and
`report_in_sample` columns identify a report within an action that
spans several inputs. For example, report 12 of 13 in the
[mixed gesture](#switching-channels-between-drags) is the second press.

For a continuous drag, the two write gaps measure the intervals to the
previous and next reports, including the final release. For a multi-write
gesture the sequence starts over on each repetition. These gaps describe
the input schedule and are separate from the latency limit. A blank means
there is no adjacent report in this sequence or an older recording omitted
the gap.

The four durations `busy_us`, `earlier_us`, `pickup_us` and `handle_us`
add up to `update_us`. The `prior_…_us` columns break down `busy_us`
and `prior_cause` identifies the overlapping frame. The intervals
measure elapsed time, including any time the OS suspended the app.
Empty phase columns mean the trace lacked that measurement. The
[phase definitions](#where-a-single-report-waited) explain which
timestamps belong to the previous frame.

#### Input batch timing

```sh
python3 scripts/bench-input.py --stages --count 500 --csv target/input-stages.csv
python3 scripts/bench-input.py --only board --p99-update-ms 1 --count 500
```

The optional [trace](devtools.md#match-state-changes-to-external-input)
aligns the Rust app with the Python driver on Unix `CLOCK_MONOTONIC`.
Each time starts immediately before writing input to the PTY. Match the
same action and sample number across these CSV rows.

| Example row | End of measurement |
|---|---|
| `board_move_decoded` | The runtime receives the first decoded report. |
| `board_burst_event_update` | A single input handler finishes. A burst of 32 produces 32 observations. |
| `board_move_update` | The last input handler and its immediate commands finish. |
| `board_move_ready` | The batch is ready to paint after the final poll and any due tick. |
| `board_move_flush` | The app finishes drawing and flushing the backend. |
| `board_move` | The reader receives the synchronized frame with the card at the requested position. |

The two processes can complete the last two operations in either order.
The [matcher](../scripts/input_stages.py) counts all 32 reports in a
burst, even across multiple draws. It rejects a missing update, skipped
final frame, bad count or clock read bracket wider than 2 µs. On the
tested Mac the shared clock has 1 µs resolution. Use in-process timings
for sub-microsecond work. Each handler stores its completion time in a
preallocated buffer. The clock calibration runs after the draw and CSV
export runs after terminal restoration. With `--bin-dir`, supply `board_input`
for a staged board replay. Use `--p99-update-ms` for a per-action limit
through individual handlers and the last handler of a batch, including
transport, queueing and decode.

#### Where a single report waited

For each sampled write the sum of these four columns equals
`_event_update`, including for a report superseded before repaint.
The summary identifies the individual report at p99 and prints its
four durations together. Adding four independent p99 values would
combine unrelated inputs.

| Suffix | Time charged after this report was written |
|---|---|
| `_event_busy` | Outstanding work through the previous frame observer |
| `_event_earlier` | Time from that boundary through the preceding handler within the same batch, zero for the first report |
| `_event_pickup` | Remaining interval before dispatch, including scheduling, polling and decoding |
| `_event_handle` | Dispatch, reducer and immediate commands through this report's own completion |

The `_event_prior_` rows divide `_event_busy` into six intervals. Each
starts no earlier than the report's write. These are wall times and
can include scheduling delays.

| Suffix | Part of the preceding interval |
|---|---|
| `older` | Time before the last observed batch began, including possible idle time or older batches |
| `logic` | Input, message or timer processing in that batch |
| `setup` | Frame preparation, including the terminal size check |
| `view` | Application view |
| `output` | Remaining draw work, including buffer comparison and backend writes |
| `observer` | Time between draw completion and the observation boundary |

The matching cause rows attribute the last five intervals together to
`input`, `messages`, `commands`, `tick` or `other`. The summary checks the
totals and identifies the cause when the report at p99 overlaps that
batch. A large `older` value means the trace cannot attribute all the
wait to that one batch.

For a mouse release in a shared draw, inspect
`drawer_stream_drop_event_handle` and the other three release columns.
An earlier motion can account for most of the wait. The raw
[handler times](devtools.md#match-state-changes-to-external-input)
share a single monotonic clock calibration for the entire batch.

In the app, the [Events tab](devtools.md#explore-a-long-history)
reports handler, ready and flush times relative to the first decoded
event. The Frames inspector shows those timings for one batch. For
a burst over multiple batches use the external trace to measure from
the first write through the final visible response.

#### Elapsed time and thread CPU time

Check the duration of individual reports as well as their percentiles.
One 2,000-move chat replay at 1 kHz had 25 late reports and a 2.10 ms
update p99. Fourteen consecutive reports overlapped a single timer
update. The slowest waited 14.48 ms in that part of the previous frame.
The next replay on the same build had no late moves and a 58 µs p99.
Both kept all heap counters at zero.

To distinguish time spent on the CPU from time spent waiting, we ran
a separate diagnostic build on the M1 Pro with a monotonic clock and
a thread CPU clock around the chat update. Each tick accepts at most
256 posts. The table pools eight runs per rate during channel drags,
including the timer calls during warmup. The timings include the clock
reads. The regular benchmark has no thread clock instrumentation.

| Moves per second | Measured moves | Ticks | Elapsed p99 | Thread CPU p99 | Ticks over 1 ms elapsed |
|---:|---:|---:|---:|---:|---:|
| 1,000 | 16,000 | 16,464 | 18 µs | 9.5 µs | 2 |
| 8,000 | 64,000 | 8,904 | 23 µs | 10.4 µs | 1 |

The longest tick took 2,409 µs of wall time and 120 µs of CPU time. It
processed 50 posts. The other two slow ticks took 2,342 and 2,091 µs
elapsed and consumed 42 and 27 µs of CPU time. Waiting matters to a
user even when a faster loop would recover little of the delay.
The original 14.48 ms interval has no CPU reading.

A single continuous calendar drag ends in one release. In one async
day-view replay that release took 11.71 ms to update. Eight more
2,000-move replays with the two clocks had release updates within
30 µs. Two matching terminal responses took over 1 ms. In another
3,360 short drags on this build, release p99 was 56 µs through the
handler and 402 µs through the matching PTY output. One update and
four terminal responses exceeded 1 ms. Use the short gestures to
measure release percentiles and the long ones to measure continuous
motion.

#### Allocations from terminal input through redraw

```sh
python3 scripts/bench-input.py --check-allocations --count 420 --p99-update-ms 1
python3 scripts/bench-input.py --check-allocations --drag-hz 1000 --count 2000
```

The allocation check enables the [input observer](devtools.md#match-state-changes-to-external-input)
and checks **all traced input batches**, including warmup, the first
report, split bursts and exit. It rejects absent counters, heap growth
and any allocation, reallocation or free even if the net change is zero. With
`--check-resize`, the driver checks the same counters in a separate
process while switching between 240×80 and 400×120. The two
`board_resize_` measurements run from the window-size request to the
first full repaint. Their `_event_update` rows stop at the handler.
Growing beyond the original terminal capacity can still allocate.

The shell prepares its reader after entering raw mode and before
drawing. Direct sync users should call `CrosstermEventSource::prepare`
before any reads. The previous lazy queue setup used 20 allocator
calls and 13,408 bytes on the first input on the M1 Pro. Setup now
happens at startup. On a Unix TTY the sync and async loops use the
same [raw reader](adr/0011-async-event-loop.md#raw-input-on-unix).

#### The first drag after launch

```sh
python3 scripts/bench-input.py --first-drag --only board --count 100 --check-allocations --summary
python3 scripts/bench-input.py --first-drag --only table --count 100 --async --check-allocations --summary
python3 scripts/bench-input.py --first-drag --inbox --observe-ms 1000 --count 10 --check-allocations --summary --csv target/first.csv
```

Each sample gets a new process and a 400×120 PTY. There are no warmup
gestures. The normal screen checks still apply to the pickup, motion,
drop and any burst or click. Use `--only` with `pin` (the default),
`board`, `drawer`, `table`, `calendar` or an individual calendar or grid
gesture. A group launches a new process per gesture per sample. The
gallery has to open the selected screen before the first drag.

The driver measures from each PTY write through **that report's own
handler** and the frame that displays the result. The `first_` rows in
the usual input CSV work with `scripts/input_report.py` and the same
`--p99-update-ms` limit. A group of motion reports in one write can
still share a frame. An independent `.startup.json` records process
launch through the first complete synchronized frame, plus minor page
faults and peak resident bytes where available. The memory figure
includes the program, trace, buffers and any data touched through exit.
Startup and residency have their own units and stay out of the input
budget. OS page caches can be warm between launches.

Both `first_frame_ns` and `first_input_ns` in the startup file are
relative to process launch. Their difference includes decoding and
checking the initial screen in Python. The driver reports this delay
separately. For the gallery the first input opens the requested demo,
while the channel test presses the room directly. The driver timestamps
each read before replay, caches parsed terminal parameters and shares
the immutable glyph and style of repeated cells. It still checks screen
contents before sending the next discrete action.

For chat, `--observe-ms` keeps reading frames until at least that many
milliseconds have elapsed since the opening display. The drag still
starts immediately. This lets the first wave of messages reach the
rooms before measuring peak memory. With `--inbox`, each startup record
also includes the producer and reducer counts and heap counters for
that session. `--check-allocations` audits input from first dispatch
through exit, including background work in the inbox test. Constructing
the app and its instrumentation can allocate.

#### DevTools during a drag

```sh
python3 scripts/bench-input.py --only events --check-allocations --summary
python3 scripts/bench-input.py --only events --async --check-allocations --summary
```

The [DevTools replay](../scripts/devtools_input.py) sends a fixed
300 motions, checks the card at every position, drops it, then opens
DevTools with the legacy F12 sequence. It verifies that the last 256
motions and both presses and releases appear in the
[Events table](devtools.md#inspect-individual-input-reports), visits
all four tabs and closes the overlay. The moved card must still be
in its new column. `events.csv` and `async-events.csv` include handler
and terminal times from the PTY write. The live table starts at
dispatch, after input delivery and decoding.

The [observer microbenchmark](../crates/rstui-devtools/tests/history.rs)
recorded 17,600 synthetic reports across 1,600 batches on the M1 Pro.
Updating the histories averaged 4.57 µs per 11-report batch. Including
a 400×120 redraw of Events on the memory backend, the mean was 39.4 µs
and p99 was 44.7 µs. There were no allocations, resizes or frees from
the first dispatch through clearing the histories. The supplied frame
timings in this test are synthetic. Use the PTY replay above to include
actual dispatch and rendering.

#### Recording individual drag reports

```sh
cargo run --release -p rstui-devtools --features keymap,ai --example input_cpu -- record
cargo run --release -p rstui-devtools --features keymap,ai --example input_cpu -- inspect
python3 scripts/bench-cpu.py --input --runs 9
cargo test --release -p rstui-devtools --test history -- --nocapture
```

The gallery's [Events tab](devtools.md#inspect-individual-input-reports)
keeps handler and flush percentiles for 256 reports per kind. Each
distribution stores the last values in arrival order and a sorted
copy in one allocation. A replacement moves only the intervening
slice. Windows longer than 256 reports use a balanced tree. A single
sample also uses the tree, which has no traversal at that size.

The `record` replay sends one motion per frame with the same synthetic
durations on each build. The `inspect` replay also queries the statistics
after every report. These timings include the meter and observer. They
exclude the terminal and the app's own event handling. Each batch has
64 reports and checks all heap counters. The table shows per-report
medians across nine alternating pairs of 64,000 reports on the M1 Pro.
Both versions ran the same driver. The earlier code is at `bd92bfa`.

| Work | Time before → after (ns) | Instructions before → after | Cycles before → after |
|---|---:|---:|---:|
| Record | 383 → 163 | 3,702 → 1,862 | 1,187 → 506 |
| Record and inspect | 556 → 203 | 5,331 → 2,453 | 1,729 → 630 |

A second test drove batches of eleven reports through the adapter
and drew Events at 400×120. Median recording time per batch went
from 5.23 to 3.29 µs. Including the draw, median frame p99 went
from 55.5 to 44.0 µs. Each run checked all 17,600 reports and their
1,600 draws, including the first update, with zero heap calls.

The full terminal results were mixed. The following medians use six
alternating pairs per workload. The CPU count includes every app thread
from the first movement through the release. Both p99 columns start at
the input write. The update column includes every motion, even one
superseded before painting. The last column totals individual motions
over 1 ms across the six runs.

| Replay, moves per run | Instructions/report | Update p99 (µs) | PTY p99 (µs) | Late updates |
|---|---:|---:|---:|---:|
| Board, 1,600 at 1 kHz | 230,303 → 227,319 | 67.1 → 60.6 | 158 → 146 | 0 → 4 |
| Threaded output, week, 2,000 at 1 kHz | 241,826 → 241,912 | 83.5 → 75.9 | 255 → 230 | 6 → 28 |
| Async board, 8,000 at 8 kHz | 253,027 → 252,264 | 62.4 → 65.0 | 131 → 140 | 27 → 0 |

All 48 sessions, including separate checks of the Events panel, verified
the visible results and reported zero heap calls. Recording costs fell consistently in
the isolated tests. The live tests show that the meter accounts for
a small fraction of the cost of a drag. The high-rate run had fewer
late updates alongside a slightly higher median p99.

#### Split mouse reports

```sh
python3 scripts/bench-input.py --split-mouse --count 240 --check-allocations --summary
python3 scripts/bench-input.py --async --split-mouse --count 240 --check-allocations --summary
RSTUI_ESC_DELAY_US=4500 python3 scripts/bench-input.py --inbox --split-mouse 1500 --count 135 --check-allocations --summary
```

The driver splits the motion and release sequences immediately after
Escape, the only byte shared with a bare cancellation key. It waits
150 µs by default between writes and verifies the emitted report kinds,
the moving preview, committed pin and a real cancelled drag. The first
write starts the timer. The CSV includes `_wire_gap` through the start of
the second write and `_after_gap` from there to handler completion.

On a Unix TTY a lone Escape waits up to 500 µs by default for a
continuation. This applies to standalone Escape only, including the
first byte of a split sequence. An explicit Escape key report such as
CSI 27 u is unambiguous. With an unusually slow transport, raise
`RSTUI_ESC_DELAY_US` at startup. Values from 0 to 1,000,000 are accepted.
Zero dispatches a lone Escape immediately. A continuation arriving
after a cancellation has already been delivered cannot be recovered.

Both the nominal split and the actual send times matter. A preempted
writer can exceed the selected delay. The replay reports measured gaps
and the duration of the continuation write on timeout. Use the default
continuous motion checks to measure unsplit input separately.

#### Comparing the sync and async loops

```sh
python3 scripts/bench-input.py --count 420 --check-resize --check-allocations --summary
python3 scripts/bench-input.py --async --count 420 --check-resize --check-allocations --summary
python3 scripts/bench-input.py --async --drag-hz 1000 --count 2000 --check-allocations --summary
python3 scripts/input_report.py target/input/*.csv
```

`--summary` enables timestamps and shows microseconds for each
action. The event columns count individual inputs through their own
handlers. The batch p99 covers completion of the last handler, so
a burst of 32 moves has 32 event samples and one batch sample.
The PTY columns end at receipt of the bytes for the verified update.
Both sets report how many observations exceeded 1 ms. A passing p99
can still include isolated long stalls.
For discrete actions, the slowest p99 line breaks down the **same
sample** by prior work, input pickup and handler time. Adding p99s
from separate phases can combine unrelated delays. The CSV retains
the original samples and phase boundaries.

Use `--async` for the same gestures with the Tokio driver on one UI
thread. This builds the examples with their `async` feature. Each
process prepares its scheduler before entering the terminal, including
one yield and a 1 ms timer wait. The runtime polls its event stream during setup,
preserving any early event or error. The heap check starts after the
initial draw. It includes the first interaction, timer changes while
dragging and the exit input. It excludes startup and terminal teardown.
The [timer regression test](../crates/rstui/tests/tick_cost.rs)
also checks 2,000 idle and active rate changes in isolation.

#### Dragging while a worker delivers chat messages

```sh
python3 scripts/bench-input.py --inbox --only chat --count 420 --check-allocations --summary
python3 scripts/bench-input.py --inbox --only pin --count 420 --check-allocations --summary
python3 scripts/bench-input.py --inbox --drag-hz 1000 --count 10000 --check-allocations --summary --csv target/live.csv
```

`--inbox` selects the Tokio driver and replaces UI-generated traffic
with a thread targeting 50,000 posts per second across 10,000 rooms.
The thread computes the number of posts due from elapsed time and
sends each post separately. If the 4,096-slot inbox fills, it keeps
the next sequence number and retries. The UI checks the sequence
of every post. The trace covers the first interaction through exit.
`InputTrace::session_heap()` also includes iterations driven entirely
by the producer, so a quiet input trace cannot hide a worker allocation.

The last command saves input samples in `target/live.csv` and delivery
statistics in `target/live.traffic.json`. The displayed rate counts
posts processed before the UI closed, including driver setup in the
elapsed time. The example drains the remaining queue after exit and
checks that every accepted message was accounted for. Startup,
teardown and exporting the traces are outside the heap measurement.

On an M1 Pro at 400×120, a 10,000-move run at 998 reports/s
processed 522,636 posts (49,995/s) with no queued posts at exit and
no allocator calls after the initial draw. Input reached the handler's
end in 24 µs at p50 and 245 µs at p99. The corresponding PTY times
were 48 and 444 µs. The UI painted 9,968 positions, with the other 32
motions sharing a later update. Thirty-three reports took over 1 ms
to finish their handlers. At 8 kHz during other benchmarks, update
p99 reached 1.35 ms and PTY p99 reached 3.17 ms. Use both per-report
and latest-position measurements to spot contention.

#### Pinning and unpinning a channel

The transcript uses fixed columns and clips long bodies. When a room
narrows after a drop, the left pane can copy visible immutable posts
and repaint the right margin. On unpin it can reuse those posts only
if the narrower pane had room for every possible message. A different
room, a hidden tail, a missing previous frame or an overlapping drag
label can require a fresh draw. The [chat tests](../crates/rstui-kitchen-sink/examples/chat/tests.rs)
compare every cell against a fresh render around the clipping boundary.

This comparison used 60 paused 400×120 pin and unpin cycles per mode on
the M1 Pro. It measured child instructions and elapsed time from a PTY
write until the matching frame arrived. Each pair sent the same number
of bytes. The optional [REP escape](#compressing-repeated-text) must be
supported by the terminal.

| Gesture | Median instructions before | After | Median time before | After | Bytes |
|---|---:|---:|---:|---:|---:|
| Drop channel | 4,481,122 | 2,990,726 | 615 µs | 521 µs | 23,584 |
| Unpin | 4,616,558 | 3,089,557 | 653 µs | 513 µs | 23,292 |
| Drop with REP | 4,024,147 | 2,539,356 | 304 µs | 231 µs | 2,572 |
| Unpin with REP | 4,144,132 | 2,654,092 | 282 µs | 248 µs | 2,175 |

A second change in [the ANSI encoder](../crates/rstui-crossterm/src/backend/runs.rs)
checks a long run of unstyled spaces with a truecolor background.
If the new background differs, the old glyph and foreground cannot
affect whether the cell changed. The normal scanner takes over on
a possible match or any style change. In a separate 120-cycle test
using the same gesture, median instructions per drop fell from 3,021,692
to 1,924,482. Unpin fell from 3,091,740 to 2,013,860. Median time to
the matching drop frame fell from 455 to 417 µs. The output was
unchanged with and without REP. Four alternating trials of Markdown,
chat and eight drag gestures put the largest instruction increase at
0.04% for scrolling Markdown.

Use [the live drag test](#dragging-while-a-worker-delivers-chat-messages)
to include incoming posts and scheduler delays.

#### Grouping live message sends

```sh
cargo test --release -p rstui --features async --test inbox_cost -- --nocapture
python3 scripts/bench-cpu.py --delivery --runs 9 --csv target/delivery.csv
```

This check fills a 512-slot inbox and drains it in order 1,000 times
on one thread. The two runs send the same IDs individually or in groups
of 16. They use the same receiver, check every ID and assert that all
heap counters stayed at zero. The CPU driver uses macOS process
counters and excludes channel setup. It reports one fill and drain
as one batch.

In the [chat example](../crates/rstui-kitchen-sink/examples/chat/inbox.rs),
a producer wakes roughly once per millisecond. It groups up to 16
posts already due, never waits for a group to fill, and retries from the
first post the inbox could not accept. The UI sees one event per post.
See [delivery guarantees](runtime.md#wake-an-idle-app-with-new-messages).

Nine delivery trials (single sends first) on an M1 Pro reduced the median time
for 512,000 messages from 13.63 to 9.24 ms. In nine separate CPU trials,
the median cost per fill and drain fell from 240,741 to 164,459 instructions
and from 42,220 to 28,919 cycles. Repeating the [CPU check](cpu-cost.csv) at
`6e02773` gave 240,731 and 164,218 instructions respectively, a
31.8% saving. Cycle counts were 42,013 and 28,382.

For the end-to-end comparison we dragged a channel with
`--inbox --cpu --check-allocations`. Each row compares single sends with grouped sends
over six pairs, alternating which binary ran first. The 1 kHz trials used
2,200 moves each and the 8 kHz trials used 10,000. Coalescing used
`--output-thread --coalesce-output` with one slot. CPU includes the worker
and the release. Event p99 includes every move, even if several share a
frame. Each entry is a median across trials.

| Chat drag | Instructions/report | Cycles/report | Painted moves | Event p99 (µs) | PTY p99 (µs) |
|---|---:|---:|---:|---:|---:|
| Direct 1 kHz | 313,975 → 307,136 | 186,676 → 175,187 | 2,200 → 2,199 | 88.4 → 84.2 | 137.0 → 140.0 |
| Coalescing 1 kHz | 350,356 → 344,594 | 165,162 → 170,635 | 2,200 → 2,200 | 51.4 → 58.5 | 103.5 → 112.0 |
| Coalescing 8 kHz | 162,428 → 161,600 | 97,167 → 87,732 | 9,976 → 9,978 | 65.3 → 53.8 | 116.0 → 98.0 |

All 36 runs delivered between 49,519 and 49,993 posts/s, with zero
measured heap calls. The app drained 1,068 posts after the last paint
across the 36 runs and checked all 3,558,182 accepted IDs. Grouping
reduces CPU work most clearly in the isolated queue. The 1 kHz
coalescing case used fewer instructions but more cycles and had
higher tail latency. The 8 kHz case improved on both latency measures.

#### Input while the terminal is blocked

```sh
python3 scripts/bench-input.py --hold-output-ms 4 --count 100 --check-allocations --summary
python3 scripts/bench-input.py --hold-output-ms 4 --count 100 --check-allocations --summary --output-thread
python3 scripts/bench-input.py --inbox --drag-hz 1000 --count 2000 --summary --output-thread
```

Add `--output-thread` to `cargo xtask bench --check-input` to rerun
the full set of PTY checks in this mode. The command adds two
200-sample checks at a requested 4 ms pause, one per runtime. The
1 ms p99 limit applies to state updates. Files go to
`target/input-threaded/` so the direct results remain available.

The [overlapping press test](../scripts/press_during_drop.py) pauses
message delivery, pins a channel and reads only the synchronized-update
marker at the start of the drop frame. It immediately presses a different
room. The reader then pauses for the requested number of milliseconds
(0 to 50) before it resumes draining the PTY. The driver requires both
the pinned room and the new drag instruction on screen. The CSV includes
the measured pause as `pin_reader_hold`. The OS can extend a sleep and
some devices can buffer the whole frame.

The [optional output thread](runtime.md#overlap-input-with-terminal-output)
allows input handling to proceed while one frame is being written.
`--output-thread` reports `_submit` in place of `_flush`. Every update
sample still ends at the handler and every PTY sample still ends at the
read with the matching state. Without the flag, the driver clears
`RSTUI_OUTPUT_THREAD` for a direct comparison.

In 100 presses per mode on the M1 Pro with a 400×120 PTY, a requested
4 ms pause held reads for a median 6.016 ms. A requested 16 ms pause
held them for 24.020 ms. No heap calls were recorded during input.

| Requested hold | Direct update p99 | Worker update p99 | Direct PTY p99 | Worker PTY p99 |
|---|---:|---:|---:|---:|
| 0 ms | 405 µs | 30 µs | 811 µs | 911 µs |
| 4 ms | 6,532 µs | 19 µs | 6,976 µs | 6,937 µs |
| 16 ms | 24,647 µs | 42 µs | 25,081 µs | 25,043 µs |

The worker helps input that overlaps a slow write. Direct delivery
can be faster for an uncongested terminal. In a separate 1,000 Hz drag
while a worker supplied messages, both modes painted all 2,000
positions. Median time through the PTY was 56 µs with direct writes
and 62 µs with the output worker. The terminal still needs time to
parse and display those bytes.

#### Continued motion while the terminal is blocked

```sh
python3 scripts/bench-input.py --hold-output-ms 12 --hold-moves 8 --count 100 \
  --check-allocations --summary --output-thread --output-frames 9
```

`--hold-moves` follows the press above with up to 32 drag reports
on a fixed 1 kHz schedule. Reserve at least one millisecond of pause
per move. This test checks that the first room is pinned and the
second room's drag preview appears at its last requested coordinate.
It validates the order and timestamps of all motion handlers,
including those sharing a repaint. In the `pin_follow` row the event
columns include the press and all moves, timed from their own writes.
The batch and PTY columns start at the last move so the intentional
spacing between reports does not count as input lag.

With eight moves and 100 gestures per depth on the M1 Pro, all modes
processed all 900 timed events without heap calls at 400×120. Each
trial requested a 12 ms pause. Median actual holds ranged from 13.07
to 14.02 ms.

| Output | Event p50 (µs) | Event p99 (µs) | Events over 1 ms | Final move to PTY p99 (µs) |
|---|---:|---:|---:|---:|
| Direct | 10,332 | 14,372 | 900 | 6,907 |
| 1 frame | 9,370 | 13,516 | 800 | 7,068 |
| 2 frames | 8,360 | 12,443 | 700 | 6,958 |
| 4 frames | 6,351 | 10,425 | 500 | 6,934 |
| 8 frames | 31 | 6,438 | 100 | 7,078 |
| 9 frames | 31 | 38 | 0 | 7,046 |
| 16 frames | 20 | 55 | 0 | 7,073 |

Nine slots accommodate the outstanding drop, the press and seven
intermediate positions before the final handler runs. When the next
submission fills the queue the runtime waits for space. This keeps
input processing responsive through a brief stall. It cannot speed
up a blocked device. A larger queue can increase the age of the
displayed frame under sustained load.

The [runtime option](runtime.md#overlap-input-with-terminal-output)
defaults to one slot when enabled. The direct writer remains the
default. `cargo xtask bench --check-input --output-thread` checks the
nine-slot case above on both runtimes as well as the single press.

#### Finishing the drop during the pause

```sh
python3 scripts/bench-input.py --hold-output-ms 12 --hold-moves 8 --hold-drop \
  --count 100 --output-thread --coalesce-output --check-allocations --summary
```

The second room is released one millisecond after the last move. The
driver checks the ten event kinds in order and waits for the new pinned
room and the restored toolbar. Each event sample starts at its own PTY
write. The batch and matching output times in `pin_follow_drop` start
at the release. The batch time ends at its handler, even when the
runtime must wait longer before it can submit the updated frame.

With `--coalesce-output` the UI handles motions while the writer is
blocked. A single pending slot suffices for this replay. The runtime
draws the latest state once it can submit more output. Each diff that
was already submitted stays in order. Compare with the same command
without `--coalesce-output` or without either output flag. Add `--async`
for Tokio. `cargo xtask bench --check-input --output-thread` includes
the one-slot replay with coalescing in both runtimes. Look for
`backpressure-drop.csv` and `async-backpressure-drop.csv`.

Use `--hold-output-ms 40 --hold-moves 32` to exercise a longer pause.
The last write still has to reach the terminal before the new room
appears. Update latency and presentation latency can differ by several
milliseconds here.

The M1 Pro ran 100 drops per configuration at 400×120, each with a
press, eight 1 kHz motions and a release during a requested 12 ms pause.
Every run handled all 1,000 reports, verified the newly pinned room and
recorded zero Rust heap calls. All times are p99 in µs. The last
column starts at the final release and includes the rest of the pause.

| Loop | Writer | All handler times | Release handler | Release to PTY |
|---|---|---:|---:|---:|
| Sync | Direct | 13,920 | 5,012 | 5,430 |
| Sync | One slot | 12,882 | 5,012 | 5,407 |
| Sync | One slot with coalescing | 48 | 25 | 5,389 |
| Sync | Ten slots | 100 | 68 | 6,238 |
| Tokio | Direct | 14,702 | 6,652 | 7,672 |
| Tokio | One slot | 12,998 | 5,147 | 5,592 |
| Tokio | One slot with coalescing | 143 | 74 | 6,388 |
| Tokio | Ten slots | 95 | 74 | 5,874 |

At a requested 40 ms pause with 32 moves, one slot with coalescing
kept handler p99 at 240 µs sync and 233 µs with Tokio. Of 3,400 reports
per loop, 15 and 2 respectively took longer than 1 ms. During a workspace
build the same test reached 6.46 and 8.07 ms p99. In that Tokio run the
longest individual handler took 8.7 µs once dispatched. Several reports
accumulated before the app could read them. Measure on the target host
before choosing the output settings.

#### Live delivery during a stalled write

```sh
python3 scripts/bench-input.py --hold-output-ms 12 --hold-moves 8 --hold-drop \
  --hold-live --count 100 --output-thread --coalesce-output --check-allocations --summary
python3 scripts/bench-input.py --hold-output-ms 12 --hold-moves 8 --hold-drop \
  --inbox --count 100 --output-thread --coalesce-output --check-allocations --summary
```

`--hold-live` resumes the chat timer on the first drop. Add `--async`
to use Tokio. Use `--inbox` for an independent 50,000-post/s sender.
The driver reads only the first synchronized frame marker and gives
the producer a 5 ms head start before the next press. It keeps the
reader paused for the requested interval after the press. The raw CSV
records these intervals separately as `pin_reader_lead` and
`pin_reader_hold`. A run checks that chat is live, the correct room
is pinned and every report reached its handler. Each inbox run also
accounts for every accepted message and checks heap activity, including
frames with no input.

A background batch can submit a frame just as the user grabs a room.
With the output slot already full, the submission would stop the
entire event loop. The [runtime](runtime.md#overlap-input-with-terminal-output)
now keeps input active and leaves background messages queued until
there is room to submit the next frame.

The table shows the median of four paired runs on the M1 Pro. Both
builds used the same chat renderer with the label repair, one output
slot and coalescing. Only the wait before background work changed.
Each run measured 100 drops with a requested 12 ms pause, eight
motions at 1 kHz per press and 1,000 event timestamps. The median
actual pause after pressing was about 13.5 ms. Times are p99 in µs.

| Source | Update before | Update after | Release handler after | Release to PTY after |
|---|---:|---:|---:|---:|
| Sync timer | 13,919 | 55 | 20 | 5,564 |
| Tokio timer | 13,881 | 95 | 26 | 5,456 |
| Inbox producer | 13,908 | 65 | 37 | 5,497 |

Of 12,000 reports in each build, 11,870 took more than 1 ms before
the change and three did afterwards. The PTY column includes the rest
of the pause. These runs kept the handler responsive even when the
terminal could not show the new position. Scheduling can still cause
long delays. In an earlier trial during a build, with a 3 ms head
start, inbox event p99 reached 7.45 ms even with the new behavior.

With a continuously draining reader we also alternated four pairs
of Tokio runs per workload. The first four rows used a single slot
with coalescing. The last used the default direct writer as a control.
The runs sent 1,600 motions at 1 kHz or 8,000 at 8 kHz. The medians
below compare the same two builds as the stall test. The
[CPU counters](#cpu-cost-of-a-continuous-drag) include worker activity
and the release. Update p99 covers every move. PTY p99 covers the
positions that had distinct visual feedback.

| Chat drag | Instructions/report | Cycles/report | Painted moves | Update p99 (µs) | PTY p99 (µs) |
|---|---:|---:|---:|---:|---:|
| Timer 1 kHz | 246,279 → 266,629 | 117,489 → 131,993 | 1,600 → 1,600 | 139.2 → 217.6 | 220.0 → 279.0 |
| Inbox 1 kHz | 350,070 → 367,232 | 168,081 → 188,933 | 1,600 → 1,600 | 49.2 → 58.7 | 104.0 → 116.0 |
| Timer 8 kHz | 153,069 → 173,749 | 80,826 → 93,933 | 7,980 → 7,964 | 54.2 → 68.8 | 102.0 → 118.0 |
| Inbox 8 kHz | 162,072 → 181,276 | 88,699 → 90,644 | 7,960 → 7,974 | 71.2 → 56.0 | 124.5 → 100.5 |
| Inbox 1 kHz, direct | 311,227 → 311,671 | 146,013 → 156,674 | 1,600 → 1,600 | 54.0 → 62.5 | 98.0 → 117.5 |

On an unblocked terminal the single-slot checks added 5–14% to
instructions per report here. The 1 kHz timer case paid 78 µs more
at p99. The direct control changed by 0.1% in instructions and 8.5 µs
at p99. These are the costs of this first implementation. For a
terminal that keeps up, start with the default writer.

The 1 ms target includes wakeup delays. In a separate 2,000-move Tokio
run with a single threaded slot and no coalescing, a channel drag
reached **1.78 ms p99**. The first report in that four-report batch
waited 3.78 ms for pickup. Each handler in the batch ran in at most
1.1 µs. The repeat measured 274 µs p99 and still had three events
over 1 ms. Keep the individual reports when comparing runs.

#### Picking up another room immediately after a drop

```sh
python3 scripts/bench-input.py --output-thread --coalesce-output \
  --hold-output-ms 18 --hold-moves 8 --hold-drop --hold-regrab \
  --inbox --count 100 --check-allocations --summary
```

Replace `--inbox` with `--hold-live` to try the synchronous timer,
or with `--async --hold-live` for a Tokio timer. These three cases
run in `cargo xtask bench --check-input --output-thread --coalesce-output`.

The reader pauses during the first pin. While it waits, the driver
grabs design, moves eight times, releases, then grabs random one
millisecond later and moves it. It checks both the new pinned room
and the next drag label on a single screen. The trace times all
12 reports through their individual handlers. The last move starts
the PTY measurement.

A release used to end the extended batch even when the output slot
was full. Its flush blocked the next press. With coalescing enabled,
the release can now share a paint with the next drag. The app still
processes both gestures in order.

Medians of four alternating pairs on the M1 Pro, in µs, with one
coalescing slot. The median actual pause was 21.5 ms. Each trial
recorded 100 two-gesture sequences and 1,200 event updates. The second
press column counts only the 100 reports that grabbed the next room.

| Source | All updates p99 before | All updates p99 after | Second press p99 before | Second press p99 after | Last move to PTY p99 after |
|---|---:|---:|---:|---:|---:|
| Sync timer | 11,926 | 52 | 12,060 | 53 | 11,399 |
| Tokio timer | 11,966 | 94 | 12,120 | 40 | 11,441 |
| Inbox producer | 11,919 | 53 | 12,084 | 53 | 11,546 |

Across all 14,400 reports per build, the number taking over 1 ms fell
from 2,403 to two. The last move still waited for the reader. Both
builds already deferred background work while the writer was busy.

#### Writer wakeups during a drag

A continuously draining writer can finish one frame during every
pointer update. Waking the UI task on each completion wastes work
when no background source is ready. The [Tokio loop](runtime.md#overlap-input-with-terminal-output)
now waits for a timer, command or inbox delivery before registering
that wakeup. Press, motion, release and scroll reports can still wake
it independently.

The M1 Pro comparison below used a single coalescing slot at 400×120.
Each row shows medians of eight alternating pairs. Both builds already
handled a second grab during a blocked drop. The only change was the
registration order for background work. A 1 kHz run contained 2,200
moves and an 8 kHz run contained 10,000. The CPU counters include the
release. Update p99 covers every move.

| Chat drag | Instructions/report | Cycles/report | Painted moves | Update p99 (µs) | PTY p99 (µs) |
|---|---:|---:|---:|---:|---:|
| Timer 1 kHz | 265,172 → 248,517 | 132,969 → 149,051 | 2,200 → 2,200 | 154.3 → 177.8 | 254.5 → 273.5 |
| Inbox 1 kHz | 364,509 → 350,214 | 163,607 → 179,048 | 2,200 → 2,200 | 46.4 → 58.9 | 87.0 → 114.5 |
| Timer 8 kHz | 173,325 → 152,687 | 86,561 → 82,284 | 9,978 → 9,977 | 54.1 → 51.7 | 93.5 → 100.5 |
| Inbox 8 kHz | 181,558 → 162,418 | 97,242 → 94,432 | 9,976 → 9,979 | 61.7 → 60.1 | 112.5 → 105.5 |

This reduced instructions per report by 4–12% and changed the
median number of painted positions by at most three. At 8 kHz both
update p99s changed by less than 3 µs. At 1 kHz the loop spent
9–12% more CPU cycles and update p99 rose by 13–24 µs. These results
include queuing and scheduling on this host.

Shorter pairs also show the sensitivity to other work on the host. In
an earlier four-pair test with 8,000 timer-driven moves at 8 kHz, p99
went from 67 to 143 µs. The slower reports overlapped earlier timer
work. A direct 1 kHz inbox control went from 315,963 to 315,174
instructions per report. Run the [drag CPU check](#cpu-cost-of-a-continuous-drag)
with and without `--output-thread --coalesce-output` on the target Mac.

In a separate four-pair replay of the [second grab](#picking-up-another-room-immediately-after-a-drop),
the Tokio timer's median event p99 changed from 105 to 86 µs and the
inbox result from 71 to 69 µs. The reader still imposed about 11.6 ms
of latency on the visible response.

#### Switching channels between drags

```sh
python3 scripts/bench-input.py --inbox --output-thread --coalesce-output \
  --hold-output-ms 18 --hold-moves 8 --hold-drop --hold-regrab \
  --hold-key --count 100 --check-allocations --summary
```

This variant of the [two-gesture replay](#picking-up-another-room-immediately-after-a-drop)
sends Down between the release and the next press. It checks that
announcements is active, design is pinned and the drag label for
random is in the right place. Each run has 100 sequences of 13 events
scheduled one millisecond apart. Receipt of the matching terminal
output is timed from the last move.

With one coalescing slot, Down used to force a flush before the next
press, despite the previous output still blocking the writer. The
runtime now keeps handling key and mouse reports in arrival order
while the writer is busy. The existing 1,024-report and 50 ms limits
still apply. Switching a channel does not have to wait for the frame
showing the previous selection.

The following figures compare four alternating pairs per source on
the same M1 Pro, in µs. Each column shows median p99 across the four
trials. The second press is the first event after Down.

| Source | All events before | All events after | Second press before | Second press after | Final move to PTY after |
|---|---:|---:|---:|---:|---:|
| Sync timer | 10,408.1 | 48.6 | 10,645.8 | 47.9 | 9,963.5 |
| Tokio timer | 10,413.8 | 76.5 | 10,547.5 | 55.8 | 10,131.0 |
| Inbox producer | 10,385.3 | 51.2 | 10,596.3 | 39.3 | 10,116.5 |

Across 15,600 timed events per build, the number taking longer than
1 ms fell from 2,401 to two. All 24 trials completed without heap
operations in the measured path. The median observed pause was about
21 ms in both versions. The reader still had to resume before it
could display the new state.

#### Resizing during a drag

A timer can draw at the new size before the resize signal reaches the
reducer. The gallery and chat examples check the layout captured on
press before showing a preview or committing a release. The driver
requires a clean first repaint with a single card and no stale marker.
It pairs each resize with the matching `resize-WIDTHxHEIGHT` event
even if a button release arrives in the same batch. The event time is
the completion of the resize handler. The batch time includes any
remaining handlers. The `_reflow_lead` samples show how far the first
valid PTY repaint preceded that handler, or zero when the handler
finished first. The summary calls out early reflows.

#### Continuous pointer motion

```sh
python3 scripts/bench-input.py --drag-hz 1000 --count 2000 --csv target/motion.csv
python3 scripts/bench-input.py --drag-hz 8000 --only pin --count 8000 --csv target/pin.csv
python3 scripts/bench-input.py --drag-hz 1000 --only drawer --count 2000 --check-allocations
python3 scripts/bench-input.py --drag-hz 1000 --only table --count 2000 --check-allocations
python3 scripts/bench-input.py --drag-hz 1000 --only calendar --count 2000 --check-allocations --async
```

The [streaming driver](../scripts/drag_stream.py) holds a board card or
chat channel and sends SGR motion reports, then a release. Use
`--only drawer` to move a full-height divider. Each 280-report sweep
visits odd columns moving left, then even columns moving right. This
keeps both sides of the turn distinguishable even if several reports
arrive together. Pickup and release have their own columns.
It continues writing on schedule even if the application is still
rendering. The sender actively polls during the last millisecond of
each interval and drains output while it waits. A late sender resumes
from the actual write if more than a third of an interval elapsed.
Use the reported rate and gaps to check how closely the host matched
the requested frequency. The driver itself can occupy one core.

To measure sender overhead on the M1 Pro, we ran 18 more async divider
tests at 1 kHz, with 2,000 moves each. We varied the active waiting
period of the external Python driver in six rotating sets. Its CPU time
covers the motion loop and excludes the app. The gap error is the absolute
difference between the measured write interval and 1 ms. The columns
show medians across the six runs per setting.

| Active wait (µs) | Sender CPU (% of a core) | Actual moves/s | Gap error p99 (µs) | Event p99 (µs) |
|---|---:|---:|---:|---:|
| 1,000 | 99.4 | 999.5 | 10 | 100.8 |
| 320 | 15.2 | 976.8 | 520 | 441.1 |
| 150 | 8.2 | 985.6 | 371 | 418.0 |

The standard driver keeps the 1,000 µs window for more uniform input
timing. [All 18 replays](driver-waits.csv) include observed rates,
latencies and positions painted. The live app has no such active sender.

For a continuous [gallery replay](../scripts/gallery_input.py), choose
`--only calendar` for day, week, month and agenda, or `--only table`
for reordering and resizing. You can also select `day`, `week`, `month`,
`agenda`, `column` or `divider` separately. Each path repeatedly crosses
known time slots, dates or columns and ends in one verified drop.
The checker matches the appointment title, selected column style or
divider position before checking the final state.

If the pointer crosses several slots and ends on the original slot
within one batch, there may be no visible change. The trace still
reports the measured handler and flush times for every input. In this
case `_stream` charges the time through the next verified position
or release as a conservative upper bound. `_stream_latest` only counts
distinct visible changes. An old frame cannot acknowledge a new move.

The first three 1 kHz runs with per-event tracing on a busy M1 Pro
all passed the heap checks and all missed at least one 1 ms input
target. In the first run, individual handler completion p99 was
1.38 ms for board motion, 0.75 ms for pinning and 1.18 ms for the
drawer. Pinning reached 2.76 ms in the second run. This is why the
check includes queueing and reports late events even when a newer
pointer position has already superseded them.

If both PTY buffers fill, the driver keeps reading output while waiting
for input space. It records the timestamp of the first write attempt
and retries only the unsent bytes. This preserves report order and
charges the delay to the blocked report.

The driver timestamps each write and read. Once the gesture ends it
matches the app's ordered event counts to the reports and checks the
last pointer position of each batch against the decoded terminal grid.
It verifies that the old preview clears and that the release commits
the card, pinned room or resized drawer. Chat continues receiving messages.

| Metric suffix | Time from the report's actual write |
|---|---|
| `_stream_event_update` | Through this report’s own handler, including immediate commands |
| `_stream_update` | Through the last handler in its batch, an upper bound for an earlier report in the batch |
| `_stream_flush` | Through completion of that batch's draw |
| `_stream` | Through receipt of the new position or drop that superseded it |
| `_stream_latest` | Through receipt, counting only the final move visible in each painted batch |
| `_stream_drop_update`, `_stream_drop` | The single release through its handler and verified presentation |

The first four metrics include every motion report, even those sharing
a redraw. The script prints the number of distinct positions that were
painted. For a distribution across many releases, use the ordinary
`--only board`, `--only pin` or `--only drawer` test. These tests end at the PTY
reader and exclude a graphical terminal's display refresh.

The CSV includes a second set of timings for every **distinct painted
motion**. Join these by sample number within a gesture. Release and
superseded reports stay in the original per-report measurements.

| Suffix after `board_stream`, `pin_stream` or `drawer_stream` | Interval |
|---|---|
| `_dispatch` | First write in this batch to the first decoded event |
| `_busy` | Portion of dispatch time before the prior batch finished, including ticks |
| `_pickup` | Remaining dispatch time, including scheduling, PTY transport and decoding |
| `_handle` | First decoded event through all handlers and immediate commands |
| `_settle` | End of handlers to state ready, including any due tick |
| `_draw` | State ready through terminal flush |
| `_view`, `_backend` | App's view and remaining draw work respectively |
| `_latest_update` | **Last** motion write in the batch to end of handlers |
| `_latest` | Last motion write to matching terminal bytes |

The ordinary `--stages` test exposes the same breakdown. It labels
dispatch `_decoded`. For a burst split across draws, busy and pickup
refer to the first event. Handler, settlement, view and backend times
are summed over all its batches, excluding gaps between them.

A busy interval can include a scheduling pause. The driver and the
application run in separate processes. A PTY reader can receive the
last bytes just before the application records completion of the
flush. Do not subtract their percentiles to infer display latency.

An allocation-checked 400×120 M1 Pro replay with `--count 420`
counted 19,391 reports in 5,291 input batches with zero allocations
and zero frees, including startup interactions and exit. The 420
measured board moves reached app state at 46 µs p99. Pinned drops
took 101 µs p99. In the five slowest pin drops by update time, the
median time waiting for prior work was 105 µs. Median pickup took
2 µs and handling took under 1 µs in those same five samples.

Separate continuous runs with allocation counting enabled measured
all writes to handler completion and the latest position to matching
terminal bytes. Each row is one run. Load matters, particularly at
lower event rates where the receiver can sleep between updates.

| Gesture | Requested Hz | Sent/s | Distinct positions | All updates p99 (µs) | Latest PTY p99 (µs) |
|---|---:|---:|---:|---:|---:|
| Board | 125 | 124 | 100 / 100 | 338 | 788 |
| Pin channel | 125 | 122 | 100 / 100 | 941 | 1,182 |
| Board | 1,000 | 1,000 | 2,000 / 2,000 | 35 | 92 |
| Pin channel | 1,000 | 998 | 1,999 / 2,000 | 53 | 186 |
| Board | 8,000 | 7,902 | 7,908 / 8,000 | 156 | 172 |
| Pin channel | 8,000 | 7,936 | 7,916 / 8,000 | 131 | 178 |

At `f720092`, one 400×120 M1 Pro run at 1,000 Hz delivered 2,000
motions per app. The board painted 1,997 positions and chat painted
2,000. Input through update had p99s of 52 and 56 µs. Through receipt
of the newest position the p99s were 180 and 202 µs. Requesting 8,000 Hz
produced 7,951 and 7,782 actual writes per second. The two apps painted
7,869 and 5,232 positions from 8,000 reports. Chat's update p99 rose
to 1.96 ms. Both committed the release correctly. Compare actual
write rates, combined counts and tail latency together.

#### High-rate dragging on a busy screen

At `6e02773` we tested the Tokio loop at 400×120 with the default
writer and with one coalescing slot. The first four runs requested
8,000 moves/s. The last two requested 1,000/s over ten seconds.
The chat worker targeted 50,000 messages/s across 10,000 rooms.
The count of painted positions excludes motions that shared a later
paint. Every move contributes to both latency columns. CPU counters
include the release and all child threads. Each row represents one run.

| Drag | Writer | Moves | Moves/s | Messages/s | Painted | Instructions/report | Update p99 (µs) | Updates over 1 ms | PTY p99 (µs) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Board | Direct | 8,000 | 7,988 | — | 7,945 | 234,271 | 94.1 | 0 | 183.0 |
| Board | Coalesced | 8,000 | 7,974 | — | 7,980 | 251,107 | 65.9 | 0 | 139.0 |
| Live chat | Direct | 8,000 | 7,897 | 49,970 | 7,904 | 122,985 | 126.1 | 4 | 206.0 |
| Live chat | Coalesced | 8,000 | 7,996 | 49,768 | 7,939 | 143,343 | 96.3 | 0 | 187.0 |
| Live chat | Direct | 10,000 | 1,000 | 49,996 | 9,998 | 265,490 | 79.2 | 2 | 141.0 |
| Live chat | Coalesced | 10,000 | 998 | 49,995 | 9,980 | 316,907 | 103.0 | 19 | 203.0 |

The 10,000-move coalescing run included a 17.51 ms update despite its
low p99. Use [repeated trials](#compare-several-runs-of-the-same-gesture)
to compare writers. The full [supplementary input results](input-extra.csv)
include release, first-drag, split-report and stalled-reader tests.

```sh
python3 scripts/bench-input.py --async --only board --drag-hz 8000 --count 8000 \
  --cpu --summary --check-allocations --csv target/board-8k.csv
python3 scripts/bench-input.py --inbox --drag-hz 8000 --count 8000 \
  --output-thread --coalesce-output --cpu --summary --check-allocations \
  --csv target/inbox-8k.csv
```

#### Live terminal size and cursor

```sh
python3 scripts/bench-input.py --only board --stages --check-resize --count 500
```

On Unix the default backend keeps a handle to the controlling terminal
and still reads its current size each draw. It remembers cursor visibility
until a raw writer access or failed flush. The guard restores a hidden
cursor when the app exits. The resize probe changes the real PTY between
240×80 and 400×120 ten times during drags, checks cancellation and target
geometry, completes another drop and verifies cursor restoration.

In six alternating pairs of 500 actions per case on the M1 Pro, the
median of the per-run draw and flush medians fell from 123 to 97 µs for
Markdown, 102 to 88 µs for chat, 118 to 105 µs for board movement and
161 to 150 µs for a drop. These intervals use each sample's flush time
minus its ready time. Reader p99 varied with scheduling. For example,
movement fell from 1.49 to 1.43 ms and Markdown rose from 1.03 to
1.43 ms. Check the individual stages when diagnosing long frames.

### Pointer latency inside the runtime

```sh
cargo bench -p rstui-kitchen-sink --bench pointer
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui-kitchen-sink --bench pointer
python3 scripts/bench-cpu.py --pointer --runs 5 --csv target/pointer.csv
```

The [replay](../crates/rstui-kitchen-sink/benches/pointer.rs) uses the
same five actions in the synchronous event loop. It runs 20 warmup
transfers and measures 1,000 more at 400×120 on each backend. A timer
starts when the first event becomes available. **Update** stops after
the last reducer call for the action. **Total** includes repainting and
flushing through a memory display, the plain ANSI backend or its xterm
configuration with scroll regions. Both encoders use a counting writer.
The bytes column gives mean output per action. The view and flush
columns show their individual medians. They include
intermediate draws if a burst spans several batches. Percentiles of
individual phases need not add up to the total percentile.

This excludes OS input handling, transport and display refresh. The replay
disables animation ticks, checks the card at every painted position and
requires zero allocations and bytes across 36,000 reports on each backend.
It runs with `cargo xtask bench --check-allocations`. The optional timing
gate checks mean below 1 ms and p99 at most 1 ms for each action separately
on an idle machine.

On macOS the CPU counters cover all five actions, including the entire
burst. One unit is a complete transfer. Four M1 Pro trials with the same
replay before and after the board changes gave these medians.

| Backend | Instructions at `7cc8a08` | Instructions after | Cycles before | Cycles after |
| --- | ---: | ---: | ---: | ---: |
| Memory | 5,377,573 | 2,025,300 | 2,279,598 | 730,884 |
| ANSI | 18,020,974 | 4,566,515 | 3,855,398 | 1,114,683 |
| Xterm | 18,317,351 | 4,823,274 | 4,061,821 | 1,138,121 |

The old loop allocated 229 times per transfer. The new one borrows the
card and toast text, reserves capacity in each column and reuses the board
and sidebar. Changed tiles cover both the previous and new pointer position.
Highlighting the destination header keeps the xterm output for a crossing
to 804 bytes. Repainting the full-height target borders took 3,455 bytes.

The table below separates in-process measurements from the transport.
The runtime sample uses 1,000 xterm transfers. The PTY samples pool
four alternating pairs of runs with 200 transfers per version. All
figures are microseconds at 400×120. The PTY tail includes scheduling
delays. Press and motion p99 increased in this run despite lower medians.

| Action | Runtime p50 | Runtime p99 | PTY p50 before → after | PTY p99 before → after |
| --- | ---: | ---: | ---: | ---: |
| Press | 66 | 337 | 415 → 165 | 1,076 → 1,458 |
| Move | 68 | 292 | 383 → 160 | 1,039 → 1,552 |
| Cross | 70 | 292 | 477 → 164 | 2,362 → 1,377 |
| 32 moves | 71 | 269 | 452 → 203 | 1,143 → 1,383 |
| Drop | 72 | 288 | 517 → 193 | 2,005 → 1,901 |

### Dragging appointments and table columns

```sh
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui-kitchen-sink --bench gallery
```

The [gesture replay](../crates/rstui-kitchen-sink/benches/gallery/drag.rs)
drives data grid reordering, column resizing, settings drawer resizing
and the day, week, month and agenda views at 400×120. Each case
warms up eight transfers, then alternates destinations for 500 more.
Every press, motion and release goes through `on_event`, `update` and
a complete draw to the memory backend. **Update** ends at the reducer
return. **Total** includes the draw. Finding the next appointment or header on
the screen happens outside the timer and inside the allocation check.
The replay fails if the appointment or column stays put, a column
leaves its data behind, a width fails to change or a transfer allocates.
The optional timing check applies separately to every action.
The app checks, pointer checks, gallery and widget probe all reject
successful reallocations, even those that reduce memory use.

When a drawer dims the same cached panel across two frames, the
renderer records the exact style patch. Only the old and new drawer
footprints, margins and any other marked regions need comparison. A
different layer or tint falls back to ordinary comparison. On the M1 Pro,
across five alternating pairs of 300 transfers at 400×120, the median
time from writing a pointer report to reading the matching frame fell
from 228 to 122 µs for press, 342 to 246 µs for motion and 233 to 127 µs
for release. Motion p99 fell from 514 to 390 µs. Median state update
time was about 10 µs.

To include event polling, the runtime, view and output encoding in one
measurement, run the [pointer benchmark](../crates/rstui-kitchen-sink/benches/pointer.rs).

```sh
cargo bench -p rstui-kitchen-sink --bench pointer -- --gestures
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui-kitchen-sink --bench pointer -- --gestures --xterm drawer
python3 scripts/bench-cpu.py --gestures
python3 scripts/bench-cpu.py --gestures drawer day column --runs 5 --csv target/drag-cpu.csv
```

The benchmark checks 1,000 full transfers per case after 20 warmups.
The [paths](../crates/rstui-kitchen-sink/benches/pointer/gesture.rs)
alternate destinations and check specific cells in each frame. Each
transfer includes press, move and release. No allocation, reallocation or free is
allowed in the measured loop. The Xterm case writes to a byte counter.
The separate PTY check above includes operating system delivery.

The macOS script reads process counters once at each end of the loop.
The following figures compare the same replay on either side of the
cached backdrop change (median of five runs on the M1 Pro).

| Gesture | Backend | Instructions per transfer before | After | Reduction |
|---|---|---:|---:|---:|
| Settings drawer | Memory | 1,811,860 | 1,088,293 | 39.9% |
| Settings drawer | Xterm | 10,077,801 | 3,403,691 | 66.2% |
| Day view | Xterm | 5,122,591 | 4,834,645 | 5.6% |
| Grid reorder | Xterm | 4,360,677 | 4,072,465 | 6.6% |

A second pass compared the same seven Xterm replays with and without
selective damage tracking. Each number is the median instruction count
per transfer across five runs on the same Mac.

| Gesture | Before | After | Reduction |
|---|---:|---:|---:|
| Grid reorder | 4,075,180 | 2,295,389 | 43.7% |
| Grid divider | 4,338,836 | 2,538,686 | 41.5% |
| Settings drawer | 3,400,155 | 2,733,057 | 19.6% |
| Day | 4,835,853 | 3,894,271 | 19.5% |
| Week | 4,587,377 | 2,351,238 | 48.7% |
| Month | 4,316,262 | 2,627,003 | 39.1% |
| Agenda | 4,213,545 | 2,097,840 | 50.2% |

For wide changes on an otherwise stationary layer, the backend now
finds runs of identical line and block characters in each row. It
emits their UTF-8 bytes together, counts columns independently and stops
at a style change or an unchanged cell. Narrow dividers keep the sparse
cell path. This works with ordinary synchronized output and does not
need the terminal's repeat-character extension.

The next comparison isolates **one pointer motion** during a live drag.
Each of five alternating pairs used 20 warmups and 260 measured moves at
400×120 on the M1 Pro, with the same application, trace and PTY driver
before and after the row change. Each move waited for its own visible
result. Times run from the write to the matching frame read at the PTY.
Numbers are medians across runs.

| View | Instructions before | After | PTY median before → after | PTY p99 before → after |
|---|---:|---:|---:|---:|
| Day | 1,034,483 | 765,789 | 103 → 81 µs | 191 → 166 µs |
| Week | 388,880 | 358,404 | 47 → 45 µs | 96 → 85 µs |
| Month | 743,084 | 622,628 | 92 → 85 µs | 166 → 128 µs |
| Agenda | 534,382 | 504,060 | 53 → 52 µs | 89 → 73 µs |
| Grid reorder | 307,026 | 307,381 | 42 → 42 µs | 49 → 53 µs |
| Grid divider | 499,988 | 500,085 | 62 → 63 µs | 93 → 139 µs |

Day view used 26% fewer instructions and month view 16% fewer.
The grid paths used essentially the same number of instructions. Their
tail latencies rose in these trials, particularly the divider. OS
scheduling, terminal emulation and display refresh can all affect
latency beyond the work counted here.

The renderer tracks changes to cached layers, horizontal rules and the
exposed part of a moving panel. The backend compares the resulting row
ranges and can group single-cell vertical borders by style. In a separate
one-column drawer sweep this reduced average terminal output from 8,616
to 5,201 bytes per move across 278 interior positions. The replay checked
glyphs and styles, excluding the live clock.

A terminal resize also keeps both frame buffers when capacity permits.
Ten changes of the live PTY between 240×80 and 400×120 during board drags
previously required 20 allocations totaling 10,752,000 bytes and 20 frees.
Three repetitions with in-place resize recorded zero allocations, buffer
resizes through the allocator or frees across all 47 reports per run.
Expanding beyond the reserved size may still allocate.

Run `RSTUI_CHECK_FRAMES=1 cargo bench -p rstui --bench apps -- --resize`
for the [Traffic example](../crates/rstui/examples/traffic/main.rs).
It checks 10,000 divider captures on both grid axes, followed by 500
live width changes in a grouped 10,000-channel table. It checks the
actual handle location after each event, outside the timer. Only
release updates the layout preferences. Filesystem writes happen on
save, outside this replay.

#### Inspect a slow gesture in the event loop

`cargo xtask bench --check-input` also writes `target/input-board.csv`
and `target/input-gestures.csv`. With a worker the filenames start with
`input-threaded-` or `input-coalesced-` to match the invoking suite.
These two files always use the same **in-process** fixtures. They
exclude the PTY, window manager and display. The memory backend writes
cells and the two ANSI backends encode bytes to a counter.

To capture just one case, use a fresh output path.

```sh
RSTUI_POINTER_CSV=target/columns.csv cargo bench -p rstui-kitchen-sink --bench pointer -- --gestures --xterm column
```

Match `gesture`, `backend`, `action` and `sample` to inspect a specific
observation. A frame over 1 ms triggers a report showing the p99 and
slowest observations with their own phase times. Separate percentiles
can refer to different frames.

* `update_ns` is elapsed time from the simulated input to the last
  reducer return. It can include earlier frames of a board burst.
* `total_ns` includes the full redraw. It equals `logic_ns` for the
  event batch, `setup_ns` before the view, `view_ns` for drawing,
  `output_ns` for diff and output, plus `other_ns` for the remaining
  input and observer work. These times add up across `frames` in
  one action. Adding `update_ns` would double count part of the work.

The probe uses existing frame timestamps and writes samples after
measurement. Like the PTY trace, elapsed time includes any intervals
where the process was descheduled.

#### Refreshing timed appointments

Dropping a timed appointment on the same day changes the rows it
occupied, its destination and the overlap columns of other events.
[`DayView::repaint_timed`](widgets/calendar-app.md#moving-an-appointment-in-a-cached-day)
clears those rows, restores their hour lines and draws the current
events. The [gallery](../crates/rstui-kitchen-sink/src/screens/calendar.rs)
keeps the prior slot only for the next revision of the same panel.
Multiple drops in a single frame fall back to a full draw.

```sh
RSTUI_POINTER_CSV=target/day.csv cargo bench -p rstui-kitchen-sink --bench pointer -- --gestures --xterm day
python3 scripts/bench-cpu.py --gestures day --runs 9
python3 scripts/bench-input.py --async --only day --count 420 --check-allocations --summary
python3 scripts/bench-input.py --async --only day --drag-hz 1000 --count 2000 --cpu --check-allocations --summary
```

These medians come from nine alternating pairs of 1,000 transfers at
400×120 on an M1 Pro. The baseline is `64b2d44`. Instructions cover
the press, motion and release together. The last columns give elapsed
time from a simulated release through drawing and encoding. Neither
encoder in this table waits for a terminal.

| Backend | Instructions per transfer | Drop p50 (µs) | Drop p99 (µs) |
|---|---:|---:|---:|
| Memory | 997,589 → 404,732 | 76.9 → 27.6 | 110.0 → 35.6 |
| ANSI | 2,349,845 → 1,442,489 | 129.5 → 65.1 | 178.7 → 82.8 |
| Xterm | 2,370,880 → 1,463,929 | 125.8 → 63.2 | 180.5 → 87.7 |

With Xterm encoding, mean time in the view fell from 67.9 to 21.0 µs
and mean time in output from 60.3 to 42.3 µs. The average output per
drop stayed at 3,309.5 bytes. Handler p99 went from 0.54 to 0.58 µs.
The new code looks up the vacated slot before moving the event. All
54,000 transfers recorded zero heap calls. Eleven drops exceeded
1 ms before the change and none did afterwards in these runs.

The live tests used eight alternating pairs of the async app and a
draining PTY. Each short run completed 420 drags and checked the
matching frames. The table gives the median of each run's p99 in
microseconds. Both columns start at the input write.

| Action | Through the handler | Through the PTY reader |
|---|---:|---:|
| Press | 53.4 → 45.6 | 133 → 128 |
| Move | 46.9 → 48.4 | 162 → 175 |
| Drop | 44.8 → 47.8 | 332 → 227 |

The benefit was at release. In separate runs with 2,000 moves at
1 kHz, this change left the preview path alone. Median update p99
went from 91 to 123 µs and reader p99 from 324 to 430 µs. Of 16,000
moves on each version, 103 and 99 respectively took over 1 ms to
update. A single run on the new version reached 9.1 ms update p99.
The slowest report waited 25.7 ms on prior work, including 23.1 ms
in the output phase. Elapsed times include scheduling delays. See
[repeating box characters](#repeated-box-and-block-characters) for
a separate way to reduce preview traffic on compatible terminals.

At `6e02773`, [78 gesture cases](gesture-phases.csv) each ran three
times with 1,000 measured samples per run. The three invocations used
identical in-process backends and gestures. Across 234,000 samples,
6 took more than 1 ms through the full draw. The highest total
p99 by case was 350.79 µs.

For the Xterm encoder, the following times are in µs. Update p99 is
the 99th percentile of the time to the last reducer return. Total p99
is the 99th percentile through redraw. The final five columns come
from the **same sample as total p99**. The CSV includes that sample's
update time, run prefix and transfer number.

| Action | Update p99 | Total p99 | Logic | Setup | View | Output | Other |
|---|---:|---:|---:|---:|---:|---:|---:|
| Board move | 0.12 | 11.17 | 0.12 | 0.04 | 5.58 | 5.38 | 0.04 |
| Board drop | 0.38 | 27.08 | 0.21 | 0.04 | 6.79 | 19.92 | 0.12 |
| Column move | 0.33 | 8.08 | 0.54 | 0.04 | 4.04 | 3.38 | 0.08 |
| Column drop | 0.67 | 141.67 | 0.88 | 0.00 | 92.29 | 48.46 | 0.04 |
| Divider move | 0.17 | 19.08 | 0.08 | 0.04 | 2.08 | 16.83 | 0.04 |
| Divider drop | 0.33 | 148.83 | 0.50 | 0.04 | 96.21 | 52.00 | 0.08 |
| Drawer move | 0.12 | 90.38 | 0.08 | 0.04 | 38.21 | 51.88 | 0.17 |
| Drawer drop | 0.25 | 65.62 | 0.75 | 0.12 | 44.00 | 20.54 | 0.21 |
| Day move | 0.17 | 17.17 | 0.21 | 0.00 | 8.12 | 8.75 | 0.08 |
| Day drop | 0.75 | 103.62 | 0.38 | 0.04 | 57.79 | 45.21 | 0.21 |
| Week move | 0.21 | 15.00 | 0.12 | 0.04 | 3.42 | 11.21 | 0.21 |
| Week drop | 0.83 | 204.62 | 0.92 | 0.04 | 153.62 | 49.96 | 0.08 |
| Month move | 0.25 | 25.04 | 0.29 | 0.04 | 11.79 | 12.88 | 0.04 |
| Month drop | 1.04 | 272.42 | 2.04 | 0.12 | 178.83 | 91.21 | 0.21 |
| Agenda move | 0.21 | 11.38 | 0.17 | 0.04 | 6.29 | 4.79 | 0.08 |
| Agenda drop | 1.17 | 153.17 | 5.92 | 0.00 | 108.54 | 38.33 | 0.37 |

#### Moving a column in a large table

The [data grid](widgets/forms-and-data.md#moving-columns) changes the
display order on release. The [column move](../crates/rstui-widgets/src/data_table.rs)
visits the headers between the source and destination and the active
sort keys. It leaves the source rows and the projection in place.

```sh
cargo bench -p rstui-kitchen-sink --bench pointer -- --move-headers
cargo bench -p rstui-kitchen-sink --bench pointer -- --move-cells
python3 scripts/bench-cpu.py --column-moves --runs 9
```

This isolates the state change for six columns and 100,000 rows.
Each trial alternates between the first and last positions 1,000 times
while checking an active edit, two sort keys, grouping and a sampled
record. The table reports the median of nine paired runs on an M1 Pro,
alternating which method ran first. CPU counts include the timer,
loop and correctness checks.

| Drop action | p50 ns | p99 ns | Instructions per move | Cycles per move | Heap calls |
|---|---:|---:|---:|---:|---:|
| Move the cells in every row | 812,625 | 893,291 | 11,102,646 | 2,424,289 | 0 |
| Move the headers and remap keys | 41 | 42 | 886 | 415 | 0 |

The faster samples approach the clock resolution. Use the instruction
counts to compare the two implementations at this scale. In a separate
five-run [CPU check](cpu-cost.csv) at `6e02773`, the medians were
11,110,099 instructions for moving cells and 1,296 for moving headers. Both methods
still need a separate redraw. The ordinary gesture suite checks the
display move against the frame budget. Physical movement is a
comparison for apps that must change their backing order.

In an earlier small-table run, one PTY release took 1,073 µs, with
1,048 µs inside the handler. In six more runs all 12,000 moves finished
within 1 ms and the releases took 37–52 µs. A separate in-process Xterm
run saw a drop p99 of 1,317 µs through redraw. Ten repeats ranged
from 105 to 150 µs. Neither observation establishes the cause of those
delays. Use the [per-frame samples](#inspect-a-slow-gesture-in-the-event-loop)
to separate them from the cost that grows with the number of rows.

#### Reducing work while moving the drawer

The gallery keeps the dimmed body in its panel cache for a stationary
screen. Only the header and footer need tinting on each frame. Selection,
animation and a changed body revision still redraw the affected content.
Opening the drawer uses borrowed labels and paragraphs so that the first
cache miss on Welcome also avoids heap traffic.

On the same M1 Pro at 400×120, five runs per version gave these median
instruction counts per complete press, move and release.

| Path | Previous | With cached shading and shorter moves | Reduction |
|---|---:|---:|---:|
| Memory | 1,074,002 | 580,356 | 46.0% |
| Xterm | 2,733,707 | 2,279,646 | 16.6% |

On an Xterm-compatible backend the encoder can group matching borders
and use a short cursor move between adjacent rows. It only uses a
relative column after known printable ASCII away from the right edge.
The same drawer sweep fell from 5,201 to 4,259 bytes per move.
Replaying the two byte streams produced matching cell contents and
styles throughout the sweep, including reversal, release and cancel.
The live clock is excluded from the comparison.

The [combined layer and panel draw](composition.md#moving-a-drawer-over-a-stable-screen)
also avoids restoring cells that the drawer will immediately cover.
Nested views can skip clearing untouched cells inside the same opaque
fill. Any region touching the edge still checks for earlier strokes.

On the M1 Pro, moving the full-height drawer through two 280-position
sweeps at 400×120 took 956,848 instructions per move, down from
1,141,375. The median view took 29.3 µs, down from 70.4 µs. Five
alternating PTY runs waited for each new position. Median response
fell from 223 to 178 µs with the same 4,258 bytes per move. The
continuous replay above also measures queueing when the pointer keeps
moving before a frame arrives.

### Queued input under load

```sh
RSTUI_CHECK_FRAMES=1 cargo test --release -p rstui --features async --test pointer_cost -- --nocapture
```

This [async replay](../crates/rstui/tests/pointer_cost.rs) queues one
pointer report immediately after each pointer paint. It keeps the
inbox full, requests a tick every millisecond and scrolls a Markdown
document behind the cursor at 400×120. It skips 32 reports, then checks
4,096. All three clocks start at enqueue. **Queue** stops when the runtime
reads the report, **update** when the reducer updates the cursor and
**frame** when the observer sees the memory backend flush. These times
include intervening data and animation paints. The ordinary runtime
observer starts later, at event receipt.

After a painted input, the [runtime](runtime.md#observe-input-worker-results-and-ticks)
gives the next background batch a smaller budget. Without further
input it returns to 1,024 items or 500 µs. In this test, the pointer
remains continuously ready, so smaller batches trade data throughput
for lower input latency. The [delivery test](../crates/rstui/tests/inbox_cost.rs)
covers an uninterrupted producer separately.

On an M1 Pro these were the medians of six runs per setting with
rotating order. Times are microseconds. Data rates are approximate,
using the mean interval per pointer paint and the number of data
messages processed per paint. The original loop and the rotation-only
variant used a 500 µs limit. The smaller budgets also stop at 125 µs.

| Maximum background batch | Update p50 | Update p99 | Frame p50 | Frame p99 | Million messages/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1,024, original | 75.41 | 294.00 | 87.77 | 344.27 | 9.86 |
| 1,024, alternating | 74.34 | 154.20 | 86.66 | 178.17 | 10.97 |
| 512 | 44.06 | 91.73 | 56.38 | 115.04 | 8.42 |
| 256 | 28.44 | 81.86 | 40.77 | 113.69 | 5.68 |
| 128 | 20.33 | 54.39 | 32.50 | 85.88 | 3.61 |
| 64, current | 16.46 | 38.46 | 28.73 | 65.11 | 2.07 |

All settings used zero allocations after warmup. The replay requires
every report in order, at most one intervening background batch and
zero allocations. The optional timing gate checks the entire interval
from enqueue through draw.

#### Input after an idle wait

The same command runs a [second replay](../crates/rstui/tests/pointer_cost/idle.rs).
After painting a press on the Markdown screen, the UI polls both
sources with nothing to do. A controller in the same Tokio task
publishes 64 messages and a drag before the UI's next poll. The clock
starts at motion enqueue, after publishing the messages. Each round
checks the new position, the release and delivery of the entire burst.
No timer or worker race decides which source is ready first.

The table gives medians of nine alternating run pairs on the M1 Pro.
Each side measured 4,096 motions per run after 32 warmups. Each time
is in microseconds from enqueue. The sustained comparison replays the
continuously full inbox above with the same two builds.

| Ready sources | Runtime | Update p50 | Update p99 | Frame p50 | Frame p99 |
|---|---|---:|---:|---:|---:|
| Simultaneous wake | `e149194` | 13.13 | 15.75 | 23.00 | 26.67 |
| Simultaneous wake | Input first after idle | 0.33 | 0.42 | 10.21 | 11.00 |
| Sustained | `e149194` | 13.96 | 16.04 | 23.71 | 26.50 |
| Sustained | Input first after idle | 14.08 | 16.63 | 23.92 | 28.21 |

On the earlier runtime, a message paint preceded all 36,864 motions
on simultaneous wake. With the new rule the drag went first in all
36,864 cases. Both builds used zero heap operations. The saturated
test still alternated with at most one background batch between
motions. Its median update p99 rose by 0.58 µs in these runs.
These are in-process measurements. The sub-microsecond update
excludes terminal decoding, painting and display latency.

A later run exposed a 64-byte allocation in the test controller on
macOS when the receiver needed two batches for a burst. A 2 ms delay
after the first message reproduced it. Counting around the first
pending `Notify` registration accounted for all 64 bytes. The controller
now registers for completion before every send, including warmup.
That keeps the registration path the same whether delivery takes
one batch or several. The forced split and 20 more release runs
(81,920 measured idle wakeups) reported zero heap operations with
the same runtime and allocation assertions.

### Shared-memory plugin messages

```sh
cargo run --release -p rstui-acp-shm --example shm_rtt
cargo run --release -p rstui-acp-shm --example shm_rtt -- --owned
```

The two processes exchange 5,000 warmup messages and 200,000 measured
128-byte messages with a unique counter in each. Both count allocations.
On the M1 Pro, `recv_into` had a 0.25 µs median and 1.13 µs p99 in one
active run. Neither process allocated during the measured exchanges.
Returning owned vectors took 0.33 µs at the median and 1.38 µs at p99.
It allocated 200,000 times for 25.6 MB **per process**.

Reserve the largest expected reply in a `Vec<u8>` and reuse it with
[`recv_into` or `try_recv_into`](../crates/rstui-acp-shm/src/lib.rs).
A successful read can be empty. A failed nonblocking read keeps the
previous buffer contents. A duplex driver can call `try_send`, service
replies if the ring was full, then retry the complete message.

The [shared-memory transport](adr/0016-shared-memory-plugin-transport.md)
is opt-in. The echo measures the rings during an active exchange. Startup,
idle wakeups, JSON messages with owned fields and app updates have
separate costs. Use the new reader and writer together for the paired
publication and wakeup checks.

### Input to a plugin reply

```sh
cargo run --release -p rstui-acp-client --example plugin_latency
cargo run --release -p rstui-acp-client --example plugin_latency -- --pressure
```

The [echo plugin](../crates/rstui-acp-client/examples/plugin_latency.rs)
receives a prompt and sends it back as a log action. The timer starts
before the app broadcasts and stops when the host delivers the correct
action. This includes both queues, process scheduling and JSON. It ends
before the app paints. The pressure check sends 256 ordered 48 KiB prompts
without waiting between sends. The [host](../crates/rstui-acp-client/src/plugin/host.rs)
retries a full ring after draining replies, with a maximum of 64 events
per direction per turn.

Each run includes 500 warmup, 10,000 active and 400 idle exchanges. Idle
samples start after a 6–8 ms pause, outside the active window. The table
gives medians of six M1 Pro runs per driver with the order rotated across
all permutations. The comparison harness used the same host source,
local echo plugin and release profile for all three drivers. CPU seconds
cover both processes from launch through termination, including the pauses.

| Host driver | Active p50 / p99 (µs) | After idle p50 / p99 (µs) | CPU seconds |
|---|---:|---:|---:|
| Previous 1 ms poll | 16 / 252 | 878 / 1,808 | 2.35 |
| App wakes host, replies polled | 12 / 131 | 75 / 802 | 2.17 |
| App and plugin both wake host | 15 / 116 | 89 / 808 | 0.72 |

The last option also wakes for unsolicited or slow replies. Both sources
signal the same semaphore, so a command arriving between the empty check
and the wait leaves a wake token. The host spins for 200 µs after activity,
down from 4 ms. While parked it checks for an exited child about four
times a second. These are latency distributions on a shared machine.
Scheduling can push individual messages above a millisecond.

### Mouse wheel and batched vertical scrolling

```sh
python3 scripts/bench-input.py --only wheel --count 800 --check-allocations --summary
python3 scripts/bench-input.py --only wheel --count 800 --check-allocations --summary --async
```

The reader moves three rows per wheel event and one per arrow key.
The [scroll encoder](../crates/rstui-crossterm/src/scroll.rs) checks for a
proven vertical overlap before estimating whether to move full-width
rows. It can now emit a single SU or SD command with the actual count.
All exposed rows are repainted. Sidebars and changes outside the proven
overlap still compare every glyph and style. Unsupported terminals use
ordinary diffs.

On the M1 Pro, five paired runs of 192 wheel events after 64 warmup
events at 400×120 gave the following medians. The PTY driver waited
for the expected task at the top of a 10,000-row document and reversed
every 32 events. The dense variant added 180 changing digits per row.
Only the reader process contributed to the instruction counts.

| Rows | Instructions per event before → after | Bytes before → after | PTY median before → after |
|---|---:|---:|---:|
| Task list | 2,304,691 → 912,356 | 5,875 → 1,693 | 250 → 135 µs |
| Dense task list | 3,032,444 → 898,792 | 28,002 → 1,693 | 855 → 128 µs |

A separate replay compared 516 screens, including styles, against
`RSTUI_NO_SCROLL=1` for both full-width and column scrolling. It covered
both directions and bursts of 1 to 52 rows.

#### Corrections after a terminal scroll

On Unix truecolor output the backend scans changed rows after a
full-width or rectangular scroll. It groups adjacent glyphs with the
same styling. A newly exposed row is always painted, including spaces.
Only identical regions proven by the row cache or a frame copy can
skip comparison. When inferring a scroll from samples, the estimate
must now cover three rows of savings plus control bytes. This avoids
moving entire bands to reposition a few rules when changing tabs.
A proven copy uses the actual displacement and sidebars instead.

These M1 Pro medians compare the same 400×120 scenes across the change.
Normal scroll regions used three unpaced runs. The column mode used
four and requires [working horizontal margins](#scrolling-inside-one-pane).

| Terminal workload | Instructions/frame before | After |
|---|---:|---:|
| Gallery Markdown | 1,390,858 | 1,308,508 |
| Active room each frame | 960,777 | 864,611 |
| Gallery Markdown with column scrolling | 1,318,288 | 1,190,825 |
| Active room with column scrolling | 876,071 | 743,817 |
| Pinned panes with column scrolling | 825,770 | 714,247 |

In a separate 12-cycle Kanban replay with REP disabled, opening the
Events tab from Performance went from 5.26 to 1.98 million instructions
and from 454 to 247 µs median time to the PTY. That transition wrote
8,408 bytes compared with 7,723 previously. Closing DevTools used
31,651 bytes instead of 44,677 and took 642 µs compared with 1,016 µs.
These numbers include the terminal stream. A real display also has
its own compositor and refresh timing.

### Scrolling inside one pane

```sh
python3 scripts/bench-pty.py --size 400x120 --column-scroll --verify-screen --min-fps 1000
RSTUI_COLUMN_SCROLL=1 cargo run --release -p rstui-kitchen-sink --example chat
```

The first command models a terminal with left and right scroll margins.
The second opts a live terminal into that behavior. Only enable it if the
terminal and any multiplexer support DEC mode 69, DECSLRM and SU/SD.
`TERM=xterm-256color` alone does not establish this. Leave the variable
unset for the default full-width path. `RSTUI_NO_SCROLL=1` disables both.

After the [frame coverage changes](#sparse-updates-on-a-full-screen),
five unpaced runs per workload on the M1 Pro gave the following median
frames per second at 400×120. Every run reported zero warmed allocation
calls and bytes. The split test produces 50 messages per frame.

| Workload | Default PTY | PTY with column margins |
|---|---:|---:|
| Scrolling Markdown | 4,466.5 | 6,785.1 |
| Chat, distributed | 8,183.1 | 10,108.0 |
| Chat, busy room | 5,509.4 | 8,794.6 |
| Chat, two rooms | 1,954.4 | 8,712.3 |

Rectangular scrolls cut split chat output from 11.01 MB to 0.75 MB
and Markdown from 2.08 MB to 0.65 MB per 1,101 frames. An independent
replay compared 4,404 frames against plain diffs and passed. The PTY
reader drains bytes without displaying them. Background builds, emulator
throughput and terminal capabilities all affect live results.

### Compressing repeated text

```sh
RSTUI_REPEAT=1 cargo run --release -p rstui-kitchen-sink --example chat
python3 scripts/bench-pty.py --size 400x120 --column-scroll --repeat-chars --verify-screen
python3 scripts/bench-input.py --only drawer --drag-hz 1000 --count 2000 --repeat-chars --check-allocations
```

[REP](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
repeats the preceding character. Enable this only if the emulator
and every intermediate multiplexer support it. The shell leaves it
off by default and requires a supported Unix alternate screen with
truecolor and scrolling enabled. Custom backends can opt in via
`CrosstermBackend::with_repeat_chars(true)`. Runs stay within one
style and row. This setting uses printable ASCII exclusively. Short runs stay
literal. The separate replay model checks positions, glyphs, and
styles after each update, including scroll corrections.

On a live resize replay the median full board update fell from
75,990 to 36,568 bytes at 400×120, and from 39,709 to 26,059 bytes
at 240×80. Grouping equally styled runs on exposed rows with REP
and column margins enabled reduced scrolling Markdown from about
602 KB to 259 KB for 1,101 frames. Instructions per frame changed
by less than 1% across that last change.

An almost empty first frame can compress much better than a later
drag. The default scratch reservation on the first nonempty surface
diff is two bytes per cell rounded up to a power of two, capped at
128 KiB. For a known worst case, set `with_frame_capacity(bytes)`.
The backend retains the buffer and can grow it if an update needs
more space.

#### Scrolling a chat pane during a drag

In [Campfire](kitchen-sink.md), each post occupies one row. On a wide
grid the message ID, author and body can leave hundreds of blank
cells on the right. The view remembers the longest body it has drawn.
UTF-8 byte length bounds the number of character cells written by this
example, including any post still visible after the history wraps.
On a retained pane, moving that prefix and repairing any previous drag
label leaves the rest of the row alone.

The backend matters. With ordinary whole-row scrolling, a single pane
benefits from copying through the right edge. It gives the encoder a
matching region that needs no comparison after the terminal scrolls.
With two advancing panes the writer can try one shared scroll. With a
stationary pane the view can reuse it in place. A backend supporting
[column margins](#scrolling-inside-one-pane) can scroll only the prefix
and compare just the margins that might have changed. With any of
these strategies the encoder repaints every newly exposed cell.

Use [`Frame::prefers_full_row_scroll`](../crates/rstui-core/src/terminal.rs)
when two copies would leave identical cells. It returns the backend’s
preference. It cannot guarantee a terminal scroll. A copy made first
in the frame can also save clearing cells under the destination.
The [chat renderer](../crates/rstui-kitchen-sink/examples/chat/view.rs)
falls back to painting the posts when the previous tail no longer exists.

On the same M1 Pro at 400×120 we ran seven alternating pairs of 1,000
frames per case, starting with `f54cbe8`. These are medians of process
instructions per frame including updates. Both terminal columns use
a draining PTY. Every run checked all four heap counters.

| Chat at 50 posts/frame | Memory | Whole-row scrolling | Column margins |
|---|---:|---:|---:|
| Distributed | 26,709 → 20,419 | 76,113 → 73,720 | 76,204 → 67,773 |
| Busy room | 485,503 → 139,386 | 860,957 → 858,296 | 736,541 → 297,829 |
| Two rooms | 425,388 → 131,411 | 2,247,835 → 1,223,048 | 714,774 → 263,369 |
| Pin a room | 368,782 → 277,731 | 1,383,591 → 1,047,574 | 1,366,953 → 1,033,607 |
| Pin while scrolling | 569,731 → 367,429 | 2,894,546 → 1,919,773 | 2,545,609 → 1,762,509 |

The whole-row writer sent the same number of bytes on both versions for
each workload. With column margins, busy-room traffic fell from 740,852
to 399,982 bytes and two-room traffic from 650,409 to 518,998 bytes.
Byte counts include initial painting and 100 warmup frames. Separately,
we replayed both writers against the earlier version with scrolling
disabled. All 11,010 frames matched, including colors and attributes.

For a live check, use a worker and an independently timed drag.

```sh
python3 scripts/bench-input.py --inbox --cpu --drag-hz 1000 --count 2000 --check-allocations --summary
```

Six alternating pairs per setting each sent 2,000 moves and a release.
The worker delivered about 50,000 posts/s into 10,000 rooms. Instructions
include all child threads through release. Times are medians across runs,
in µs from a pointer write. The update column includes superseded moves.
The reader column uses matching frames. The last column measures a single
release per run. All 36 releases reached the reader in at most 794 µs.

| Output | Instructions/report | Motion update p99 | Motion reader p99 | Release to reader |
|---|---:|---:|---:|---:|
| Default | 306,911 → 304,407 | 83 → 90 | 132 → 160 | 565 → 531 |
| Column margins | 305,444 → 277,251 | 78 → 124 | 136 → 279 | 574 → 581 |
| Column margins with a coalescing writer | 348,998 → 317,110 | 151 → 67 | 334 → 127 | 584 → 585 |

CPU work fell in this test, but delivery times varied. Of 36,000 moves
per version, 82 before and 96 after took over 1 ms to update. One new
run with column margins and one with coalescing reached 1.02 and 1.10 ms
respectively at p99. At those two samples more than 980 µs elapsed
before the most recent background batch started. Both handlers ran in
under 0.3 µs. The [per-report traces](#inspect-every-input-over-1-ms)
separate this waiting from the handler.

#### Repeated box and block characters

```sh
RSTUI_REPEAT=graphics cargo run --release -p rstui-kitchen-sink --example chat
python3 scripts/bench-input.py --only day --drag-hz 1000 --count 2000 --repeat-graphics --check-allocations --summary
python3 scripts/bench-pty.py --size 400x120 --column-scroll --repeat-graphics --verify-screen
```

Only enable this mode on a terminal path that can repeat a UTF-8
character. [Ghostty's REP reference](https://ghostty.org/docs/vt/csi/rep)
explains why the mode can work in Ghostty and fail in xterm, which
limits REP to single-byte characters. Test every hop when using a
multiplexer. Use `RSTUI_REPEAT=1` for ASCII-only support and leave it
unset for the default literal output.

The matching backend setting is
`with_repeat_mode(rstui::terminal::RepeatMode::Graphics)`. It adds
box drawing and block elements (U+2500–U+259F) to ASCII support.
The writer encodes at least three adjacent identical one-cell glyphs,
all on one row and in one style, with one literal and an extra-character
count. It stops at unchanged cells. The PTY tests use an independent
screen model and reject graphics repeats unless requested.

On the M1 Pro, five interleaved runs per setting moved a day appointment
2,000 times at 1 kHz and released it. All used the Tokio loop at 400×120
with `--cpu`. Each column shows a median across runs. The traffic and
instruction counts include the release. Latencies are motion p99 in µs.

| Repetition and writer | Bytes/report | Instructions/report | Update | PTY |
|---|---:|---:|---:|---:|
| Off, direct | 4,526 | 541,178 | 54.5 | 276 |
| ASCII, direct | 3,064 | 514,533 | 49.3 | 222 |
| Graphics, direct | 778 | 468,830 | 53.4 | 136 |
| Graphics, one slot with coalescing | 778 | 485,730 | 51.4 | 130 |

The graphics setting reduced bytes by 83% and instructions by 13%
in the direct comparison. Timing still depends on scheduling. One
direct graphics run reached 498 µs update p99, almost all waiting to
receive input, with 13 reports over 1 ms. In a separate run during a
build, p99 reached 5.1 ms. Treat this option as a way to reduce traffic.

### Headless checks

A separate run passed all 24 checks with zero calls and zero growth bytes.
Each cell gives mean / p99 in microseconds with the in-memory backend.
Application means include the full playback interval. Their p99 measures
per-frame work. Scheduling stalls can raise p99 above 1 ms on a busy host.

| Workload | 250×89 µs | 284×92 µs | 400×120 µs |
|---|---:|---:|---:|
| Idle | 97 / 100 | 105 / 112 | 163 / 167 |
| Selection and paging | 96 / 101 | 104 / 109 | 160 / 164 |
| Cached document | 53 / 57 | 75 / 179 | 102 / 104 |
| Mouse move | 96 / 100 | 105 / 113 | 164 / 216 |
| Scrolling Markdown | 65 / 69 | 76 / 80 | 130 / 141 |
| Chat, distributed | 36 / 50 | 41 / 58 | 66 / 117 |
| Chat, busy room | 48 / 71 | 59 / 113 | 96 / 134 |
| Chat, two rooms | 41 / 68 | 45 / 56 | 104 / 299 |

### CPU instructions per frame

The [CPU measurements by workload](cpu-cost.csv) cover 187 cases
at `6e02773` on the M1 Pro. The file contains medians from 943
trials, including the [default applications](#current-400120-results).
Each trial runs 1,000 units. A frame, a drag, a single column move and a batch of
requests have different costs. Compare rows using the same unit and
workload. The `grid` column is `n/a` for non-rendering operations.

To reproduce a row on macOS, run `python3 scripts/bench-cpu.py` followed by
`--` and the suite name as one flag, such as `--gestures`. Omit the flag
for `headless`. Use `--runs 5` except for [delivery](#grouping-live-message-sends),
which uses nine runs. The [continuous drag test](#cpu-cost-of-a-continuous-drag)
separately reports CPU per input through release.

`scripts/bench-cpu.py` takes two macOS `proc_pid_rusage` samples of the
application process, after warmup and after the final frame. The interval
includes the checkpoint handshake. Both tables show five-run medians.
The CSV also reports cycles. Pass `--bin-dir` for a
compatible build and `--basic` for older versions without busy-room modes.

| Headless workload | 250×89 | 284×92 | 400×120 |
|---|---:|---:|---:|
| Chat, distributed | 417,592 | 455,597 | 677,745 |
| Chat, busy room | 535,774 | 591,223 | 911,371 |
| Chat, two rooms | 487,084 | 532,294 | 807,777 |
| Scrolling Markdown | 816,392 | 903,780 | 1,342,249 |

Pass `--terminal` to include input polling, ANSI encoding and unpaced
writes to the PTY. An external reader uses a separate checkpoint pipe
and drains output. The counters belong to the app process alone.

| PTY workload | 250×89 | 284×92 | 400×120 |
|---|---:|---:|---:|
| Chat, distributed | 613,027 | 636,778 | 866,514 |
| Chat, busy room | 847,026 | 906,745 | 1,254,396 |
| Chat, two rooms | 1,962,413 | 2,143,877 | 3,219,842 |
| Scrolling Markdown | 1,128,355 | 1,211,772 | 1,652,354 |

An earlier 400×120 headless measurement with terminal scrolling but before
the opaque viewport cache used 5,947,229 instructions per Markdown frame.
The opaque cache cut that by about 77% in the table above. The [later frame coverage measurements](#sparse-updates-on-a-full-screen) include further changes to the memory display. Chat copies unchanged rows from
the previous buffer and draws the exposed edge. A write invalidates any
overlapping reuse hint. See [ADR 0028](adr/0028-reusable-render-storage.md).

### Input and request handling

```sh
python3 scripts/bench-cpu.py --input --runs 5 --csv target/input.csv
cargo run --release -p rstui-devtools --features keymap,ai --example input_cpu -- sequence
```

The macOS command counts instructions per **batch**. The portable command
runs one workload and checks allocation calls and bytes. Each trial warms
32 batches and times 1,000 more. The [input driver](../crates/rstui-devtools/examples/input_cpu.rs)
checks the result of every operation. Building a profile, queuing work,
polling a terminal and rendering are outside this measurement. The
[history benchmarks](#recording-individual-drag-reports) count 64
reports per batch in both `record` and `inspect` mode.

Here are medians from five trials on an Apple M1 Pro. Both builds ran the
same driver. The baseline at `49f380f` predates scope filtering, indexed
dispatch and indexed pending request lookup.

| Mode and work per batch | Before | After | Reduction |
|---|---:|---:|---:|
| `quit` • default profile, first binding | 509 | 310 | 39.1% |
| `arrow` • default profile, unbound Up | 1,315 | 801 | 39.1% |
| `unbound` • Up among 10,000 shortcuts | 531,586 | 542 | 99.9% |
| `sequence` • five keys selecting a varying command | 3,464,687 | 5,343 | 99.8% |
| `inactive` • two editor keys while 10,000 global commands are inactive | 121,143 | 2,139 | 98.2% |
| `reply` • complete the last of 10,000+ pending sign-ins | 94,890 | 373 | 99.6% |

All six measured loops allocated zero bytes. Completing a request from
the middle of the queue still moves entries to preserve display order.
The [input allocation test](../scripts/components/key_dispatch.rs)
also sends 100,000 events, including nested focus, missing keys and
recovery from unfinished commands. See [large profiles](keymaps.md#large-profiles)
for index construction and lookup costs.

#### Reordering and submitting forms

The `groups` workload moves one of two 1,000-field records from first to
last and back, checking both ends of the moved group. The `submit` workload
validates and submits a 10,000-toggle form, then accepts the result.
Both are included in `--input` and check for zero allocations.

On the same M1 Pro, five alternating trials of the two driver functions
against `b1f88e2` and the conditional form implementation gave these
median instructions per operation, including the result checks.

| Operation | Before | After | Reduction |
|---|---:|---:|---:|
| Move a record | 10,187,472 | 368,802 | 96.4% |
| Validate, submit and accept | 1,398,178 | 1,370,361 | 2.0% |

A contiguous record now moves in one rotation. A scattered group uses
the existing ID index to record destinations and moves fields in place.
Removal compacts the field array once and traverses shared validation
dependencies once. The [allocation probe](../scripts/components/conditional.rs)
also checks scattered fields and cyclic dependencies.

#### Checking unsaved edits

The `edits` case in `python3 scripts/bench-cpu.py --input --runs 7` toggles
a field and restores it in both a 10,000-field form and a 10,000-record
array. It checks the unsaved state after each change. The updated
implementation counts active edited fields and records as they change.
Order comparisons happen during structural changes or a successful save.

Seven alternating M1 Pro runs using the same benchmark body on `fef911e`
and the incremental version measured median instruction counts of
2,568,394 and 4,020 per batch, respectively. Both used zero allocations.
A separate 400×120 release probe selected a record, toggled and restored
its conditional field, checked the two dirty flags, hit-tested and drew
the list and editor into a reset buffer. Median mean time across seven
1,200-draw runs went from 482.7 to 33.8 µs and median p99 from 1,307.3
to 90.7 µs. This excludes terminal output. The [allocation
check](../scripts/components/array_steady.rs) adds a move and undo to
the interaction.

#### Profile construction and preference changes

```sh
cargo run --release -p rstui-devtools --features keymap,ai --example input_cpu -- setup
```

The same setup driver on an M1 Pro compares `52eb0d9` with the inline
shortcut storage and shared preferences text buffer. It prepares input
strings before counting. The allocator counts new allocations separately
from total bytes, which include increases in capacity during reallocation.
For example, the unreserved 10,000-entry profile still grows as it fills.
Use `Keymap::with_capacity` to reserve once.

| Operation | Before calls | After calls | Before bytes | After bytes |
|---|---:|---:|---:|---:|
| Build three stock profiles | 86 | 20 | 20,103 | 11,716 |
| Register 10,000 single shortcuts | 10,001 | 1 | 5,048,576 | 2,359,296 |
| Build that dispatch index | 16 | 9 | 4,226,860 | 2,129,780 |
| Override one action and compile | 10,018 | 10 | 5,867,314 | 3,569,834 |
| Group the bindings into 256 preference rows | 524 | 14 | 215,812 | 314,716 |
| Refresh those rows five times | 2,600 | 0 | 923,540 | 0 |
| Audit that global profile for conflicts | 9,962 | 0 | 2,336,216 | 0 |
| Cycle the stock profiles and refresh 30 times | 1,200 | 0 | 103,320 | 0 |

Grouping retains links between repeated registrations and space for labels.
That costs more bytes on first use. The separate 10,000-alternatives
case uses four allocations and 2,001,240 bytes, up from two allocations
and 1,638,656 bytes. A temporary set keeps duplicate detection linear
on average. The before and after runs took 115 ms and 1.95 ms respectively.
The [allocation gate](../scripts/components/configure_keys.rs) also checks
reserved registration, refreshes, conflict detection for unique global
bindings and 400×120 draws.

#### Changing focus on the preferences screen

```sh
RSTUI_CHECK_FRAMES=1 cargo test -p rstui-devtools --release --features keymap --test panels -- --nocapture
```

The preferences row in this [release test](../crates/rstui-devtools/tests/panels.rs)
updates the active context, refreshes 10,000 shortcuts grouped into 256
global actions plus a scoped Help entry, changes selection and draws the
400×120 terminal. The first visible use of each group formats its label.
Changing focus reuses it. Profiles and edits have distinct revisions even
for cloned registries and profiles with the same name. Each prepared
profile now costs eight more bytes than the setup table above.

A 1,000-frame M1 Pro run with all features enabled measured 16,044 FPS
and 149.4 µs p99 with zero allocations. The former implementation rebuilt
all labels on every focus change. The new one also clips text by run,
replacing control characters with spaces and preserving the columns of
adjacent fields.

### Sparse updates on a full screen

```sh
python3 scripts/bench-cpu.py --draw --size 400x120 --runs 5
```

[draw_cpu](../crates/rstui-kitchen-sink/examples/draw_cpu.rs) changes a
channel label and moves a marker on each of 1,000 draws. The `frame` case
adds a border. The `dense` case paints the same full-screen blue pattern
before drawing the two changing elements. These medians compare the
same benchmark on the Apple M1 Pro at `5d163a1` and with frame coverage
enabled. Each number counts CPU instructions per completed draw.

| Workload | Memory before | Memory after | ANSI before | ANSI after |
|---|---:|---:|---:|---:|
| Field | 1,826,059 | 4,565 | 1,827,927 | 16,940 |
| Border | 1,884,193 | 266,070 | 1,885,520 | 614,115 |
| Uniform background | 1,912,379 | 291,775 | 1,914,322 | 304,234 |

A 300-repeat 400×120 run with these changes covered 152 widgets and
483 fixture/component pairs. The slowest mean was 199.6 µs (VirtualTable)
and the largest p99 was 421.4 µs (a complete bar chart draw). The profiler
recorded 16 samples above 1 ms out of 911,700, counting nested widgets.
Concurrent builds produced occasional misses on earlier runs. Read these
as measurements on this machine, without a real-time scheduling guarantee.

The memory backend copies affected spans into the display. The ANSI
backend compares individual cells inside those spans and encodes changes
to a sink. This isolates encoding cost from the terminal emulator and OS
writes. Use the PTY benchmark above for output volume and throughput.
A changing fill, dense writes and untracked grids can still require
examining every cell.

The same change reduced 400×120 headless Markdown from 1,342,313 to
945,990 instructions per frame, distributed chat from 677,470 to
469,060, busy-room chat from 902,438 to 610,286 and split chat from
807,753 to 544,467. These include the faster in-memory presentation.

### Opaque panels and screen snapshots

The same `--draw` command also measures a drawer covering 35% of the screen
and a modal 60% as wide and 70% as high as the screen. Both dim a framed
workspace and draw the changing label and marker. The snapshot case formats
a mixed UTF-8 screen into a reused string. These are median instructions
per operation over five runs of 1,000 iterations at 400×120 on the M1 Pro,
using the same benchmark with and without the changes to `addc19b`.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Drawer, memory | 1,312,029 | 621,404 | 52.6% |
| Modal, memory | 1,091,067 | 542,146 | 50.3% |
| Drawer, ANSI sink | 2,950,104 | 1,030,299 | 65.1% |
| Modal, ANSI sink | 2,730,061 | 1,106,822 | 59.5% |
| Format a snapshot | 1,959,933 | 590,691 | 69.9% |

`Buffer::set_style_around` skips the area hidden by the opaque panel.
The frame tracks the panel's rectangle and fill separately from the
backdrop. A mismatch makes the diff scan the full screen. A
[reference test](../crates/rstui-core/src/buffer/damage.rs) checks both
streamed and memory output against a full comparison as the panels change.

`Harness::snapshot_into(&mut text)` reuses the caller's string. Allow four
bytes per cell and one newline per row to avoid growth for arbitrary Unicode.
The display formatter writes complete UTF-8 chunks in a fixed stack buffer.

The full-screen keymap replaces every cell underneath it. It now fills
and frames the table in one pass. A smaller help panel uses the same
backdrop optimization as the modal. These additional `--draw` cases
compare `9ca5100` with that change using the same grid and five-run
method above.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Keymap, memory | 1,036,594 | 505,155 | 51.3% |
| Help, memory | 1,123,506 | 636,107 | 43.4% |
| Keymap, ANSI sink | 1,384,132 | 852,959 | 38.4% |
| Help, ANSI sink | 2,758,744 | 1,198,712 | 56.5% |

### Repeated fills and moving highlights

The `--draw` suite includes a full-screen shimmer, two bordered
loading panels, a styled donut, a large popup with and without an event
card, and a bordered paragraph with a background. These medians compare
`ab14bf1` and the new fill paths on the same M1 Pro at 400×120. Five
runs per version alternated the order, with 1,000 frames per run.
The columns count instructions per frame.

| Workload | Memory before | Memory after | ANSI before | ANSI after |
|---|---:|---:|---:|---:|
| Shimmer | 3,942,641 | 306,090 | 5,670,235 | 484,125 |
| Loading | 1,193,520 | 338,717 | 2,846,498 | 1,991,894 |
| Donut | 925,194 | 769,978 | 2,753,865 | 2,591,163 |
| Popup | 223,160 | 103,725 | 558,142 | 438,480 |
| Event card | 731,748 | 379,147 | 2,367,112 | 804,825 |
| Paragraph | 679,877 | 412,719 | 2,315,872 | 760,997 |

`Skeleton` paints bars and the moving highlight as runs. Large color
patches preserve the coverage of earlier glyphs. Where the old fill is
known, the renderer resolves the patch once and copies that cell into
the unmarked runs. The renderer still applies the patch individually
over any previous text or border. Gains depend on the surrounding
content. For example, the existing centered modal case went from
1,011,914 to 1,018,636 instructions with ANSI encoding (+0.7%).

#### Dragging over a retained view

The previous 64×32 change map covered eight columns and four rows
per bit at 400×120. It added 192 inline bytes per buffer compared
with the previous 32×16 map. A change marks the tiles it touches. Both
frames contribute to the diff so moving an overlay erases its old position.
When `Frame::reuse_region` copies more than half the frame the two buffers
share a fresh layer identity. If the overlay is small, the ANSI backend
can skip the scroll search. It still checks the changed cells exactly.

On the M1 Pro, in six paired runs of Campfire `--pin` over a PTY, the
layer identity and scroll shortcut reduced the median instructions per
frame from 2,755,942 to 2,062,390 (25.2%). In a separate comparison
the finer tiles reduced this from 2,083,895 to 2,001,401. On the board
(`--pointer`, xterm) the finer tiles reduced the cost of a complete card
transfer from 4,575,505 to 3,868,838 instructions (15.4%).

Across 33 `--draw` cases the median reduction from finer tiles was 5.7%.
The largest increase was 0.3%. These are three-run instructions per draw.

| 400×120 case | 32×16 map | 64×32 map |
|---|---:|---:|
| Border, memory | 208,515 | 78,103 |
| Border, ANSI | 475,312 | 215,596 |
| Popup, ANSI | 360,369 | 200,886 |

#### Comparing one row at a time

The current 64×128 change map records eight columns on **one** row
at 400×120. A second mask skips groups of four empty rows. Wider or
taller screens share bits across more cells. The extra precision costs
776 inline bytes per `Buffer` on the test Mac (416 to 1,192 bytes,
excluding the cell array). It adds no heap calls. The Unix truecolor
backend can now append contiguous runs of changed cells even with
scrolling and REP disabled. In this mode the byte stream must match
individual writes, including the cursor movement across any unchanged gap.

Three alternating pairs on an M1 Pro compared the previous map and
writer with the new ones at 400×120. Numbers are median CPU instructions
per complete transfer for the first four rows and per draw for the rest.

| Workload | Previous | Current | Change |
|---|---:|---:|---:|
| Card transfer, memory | 486,878 | 406,129 | −16.6% |
| Card transfer, ANSI | 1,918,875 | 969,142 | −49.5% |
| Card transfer, xterm | 1,850,840 | 991,116 | −46.5% |
| Day drag, xterm | 3,669,701 | 2,368,090 | −35.5% |
| Editor, ANSI | 1,967,339 | 1,881,118 | −4.4% |
| Loading shimmer, ANSI | 434,726 | 445,396 | +2.5% |
| Manual window, memory | 122,509 | 126,492 | +3.3% |

All 17 card and gesture cases used fewer instructions. Across the
73 cases in `scripts/bench-cpu.py` (default, `--pointer`, `--gestures`,
`--draw`, `--documents` and `--source`) 48 improved, with a median
reduction of 4.0%. The manual window had the largest increase.

The separate live trials replayed 1,600 moves at 1 kHz or 8,000 at
8 kHz, then a release through the Tokio loop. These are medians of
three paired runs using `scripts/bench-input.py --cpu --async`.
The counters include the complete child process through the verified
drop. Latencies are motion p99 in µs. PTY time ends when the driver
reads the corresponding output.

| Drag | Instructions per report | Write to update | Write to PTY |
|---|---:|---:|---:|
| Board | 396,418 → 254,292 | 57 → 49 | 108 → 91 |
| Board at 8 kHz | 392,201 → 252,713 | 79 → 41 | 153 → 74 |
| Day | 818,960 → 540,996 | 62 → 56 | 295 → 279 |
| Chat pin | 228,038 → 216,368 | 253 → 296 | 296 → 360 |
| Chat pin with worker | 327,417 → 313,488 | 46 → 50 | 87 → 104 |

The lower instruction count did not guarantee a faster response under
chat traffic. One pin run reached 7.80 ms update p99. The matching
sample included 7.75 ms in previous tick logic. The pointer handler
itself took less than 0.1 µs.

#### Incremental panel updates

```sh
RSTUI_CHECK_FRAMES=1 cargo test --release -p rstui --features async --test panel_cost -- --nocapture
python3 scripts/bench-cpu.py --pointer --runs 5
```

The [panel replay](../crates/rstui/tests/panel_cost.rs) changes one row
in a 400×120 dashboard, a second row every eighth update and a moving
preview on every frame. After warming the buffers, it checks the
allocation counters around each terminal draw and compares every
displayed cell against a fresh full redraw outside the timer.

| M1 Pro, 1,600 updates per path | Mean (µs) | p99 (µs) | Heap calls |
|---|---:|---:|---:|
| Full panel redraw | 104.24 | 129.46 | 0 |
| Update changed rows | 4.98 | 7.79 | 0 |

The [board](../crates/rstui-kitchen-sink/src/screens/board.rs) now
updates only changed columns in the panel. A separate layer draws
the selection and preview. The terminal can repair changed tiles in
both buffers after a key change. The reference and new versions
matched over 262 screens, including cell styles outside the live
header. The following figures are median instructions per completed
board transfer across five runs at 400×120.

| Backend | Before | After | Reduction |
|---|---:|---:|---:|
| Memory | 644,043 | 484,901 | 24.7% |
| ANSI | 2,507,680 | 1,910,877 | 23.8% |
| Xterm | 2,545,683 | 1,949,807 | 23.4% |

See [redrawing changed rows](composition.md#redrawing-changed-rows)
for how to include several pending edits in one update.

#### Restoring a retained view after motion

The frame driver can defer clearing a buffer that holds an opaque
layer. Start the next draw with `WidgetCache::render_frame` or
`Frame::reuse_region` for that layer. A match lets it copy just the
changed tiles and clear any surrounding margins. A miss, a different
first write or an empty draw still starts with a blank surface.
A subsequent write outside a retained pane preserves the evidence
that the pane is unchanged. A write inside invalidates it.

In five paired runs at 400×120 on the M1 Pro, a board transfer with
`--pointer` and the xterm encoder went from 3,858,076 to 2,521,368
instructions (34.6%). Median cycles fell from 847,701 to 446,959.
In five PTY trials of Campfire the distributed workload went from
766,171 to 523,315 instructions per frame (31.7%) and `--pin` fell
from 2,019,761 to 1,903,647 (5.7%). The hot and split workloads
changed by less than 0.1%. The chat view paints the larger unchanged
pane before smaller updates when its previous contents can be reused.

The live drag comparison used five pairs with alternating run order
at each rate (1,000 moves at 1 kHz and 5,000 at 8 kHz). These are
medians across trials, including time spent waiting to be scheduled.
Update is measured from writing the mouse event until the application
handles it. Latest measures from the last move in each displayed batch
to reading the matching terminal output. Positions counts distinct
moves seen by the PTY reader as a fraction of all sent moves.

| Drag | Target | Positions before → after | Update p99 (µs) | Latest p50 (µs) | Latest p99 (µs) |
|---|---:|---:|---:|---:|---:|
| Board | 1 kHz | 99.9% → 100% | 424 → 400 | 123 → 98 | 862 → 767 |
| Pin channel | 1 kHz | 99.9% → 99.2% | 253 → 755 | 124 → 106 | 504 → 1,061 |
| Board | 8 kHz | 86.2% → 93.7% | 647 → 462 | 114 → 88 | 637 → 387 |
| Pin channel | 8 kHz | 82.9% → 93.0% | 474 → 289 | 141 → 95 | 485 → 332 |

The 1 kHz pin tail got worse in this comparison. Its update p99
spanned 60–1,121 µs before and 142–6,472 µs after. Use multi-run
traces on the target machine for tail latency. All four workloads
showed a lower typical delay to the latest visible position.

#### Encoding the changing half of a split screen

On a synchronized truecolor backend with scroll regions enabled the
ANSI encoder compares the exposed parts of a partial frame by row.
It forms printable runs directly from matching slices, leaving the
retained rectangle untouched. The same fixed run and text limits apply.
A non-ASCII cell or control character ends the group. Unchanged gaps
of up to four cells can be repainted only if every glyph is printable
ASCII of the same style. The first and last runs stay in place to
preserve the terminal cursor. Other backends can still iterate
`PartialDiff::changes`.

On the M1 Pro five alternating 400×120 PTY trials gave these medians
in instructions per frame. The ordinary chat and Markdown workloads
help catch changes to paths that rarely use partial diffs.

| Workload | Cell iterator | Row encoder | Change |
|---|---:|---:|---:|
| Chat, split | 3,120,791 | 2,362,473 | −24.3% |
| Chat, pin | 1,920,588 | 1,748,114 | −9.0% |
| Chat, distributed | 536,935 | 502,473 | −6.4% |
| Chat, hot | 1,074,930 | 1,078,312 | +0.3% |
| Markdown | 1,353,807 | 1,353,591 | <0.1% |

#### Updating live channels while dragging

Campfire can keep the entire browsing surface for a drag and only
restore the label's old cells, paint the new label and update visible
counts. If new posts scroll the transcript it can still retain the
channel list independently. A badge tracks the last count displayed,
including saturation at 9,999. Changes to the active channel, pin,
capture, geometry, mode or pause state repaint the controls.

In five alternating PTY pairs at 400×120 against `6639958`, median
instructions per frame changed as follows.

| Traffic | Before | With retained controls | Reduction |
|---|---:|---:|---:|
| Distributed | 496,855 | 75,906 | 84.7% |
| Active channel | 1,081,572 | 958,735 | 11.4% |
| Split | 2,361,262 | 2,238,419 | 5.2% |
| Pinning | 1,733,925 | 1,551,196 | 10.5% |

Five pairs of continuous channel drags measured the newest position
at the PTY at 1 kHz (median 186 → 70 µs, p99 2,583 → 2,173 µs)
and 8 kHz (median 86 → 50 µs, p99 671 → 279 µs). The fraction of
distinct positions painted increased from 96.0% to 97.3% and from
86.0% to 92.7% respectively. Update p99 over **all** reports was
1,699 → 1,767 µs at 1 kHz and 1,343 → 885 µs at 8 kHz. Queueing and
scheduling delays can exceed a millisecond under load.

In the separate 500-sample test with one verified response per
action, p99 through the last handler was 45 µs for pin motion,
47 µs for release and 68 µs for opening a room. The run covered
22,911 input reports across all four scenarios including warmup
with no heap activity in traced batches.

The next pass narrowed badge checks to the intersection of visible
rooms and changed IDs. Reopening A after visiting B within one input
burst must still clear B's badge. A test compares this with a fresh
paint. Highlight changes invalidate both the previous and current
rows, including drag capture. Search and a changed viewport repaint
the room window.

Across five 400×120 trials, the median headless instruction count per
distributed frame fell from 28,257 to 25,996 (8.0%) and pinning fell
from 446,845 to 367,763 (17.7%). With PTY output, pinning fell from
1,532,377 to 1,460,404 (4.7%). Distributed PTY traffic rose 2.4% in
this comparison. The active and split rooms changed by less than 1%.

### Exact ANSI diffs and adjacent text

For streamed output, the diff iterator keeps scanning each marked span
from the last change. It skips unmarked tiles when more than half the grid
is covered, too. On a truecolor backend the encoder can append an adjacent
ASCII glyph with the active style directly. This preserves the byte order,
cursor moves and attribute transitions. The memory backend keeps its own
threshold for copying spans.

These five-run medians compare `93902d0` and the revised iterator and
encoder, alternating the order at 400×120 on the M1 Pro. The first three
cases in `--draw` below change every foreground color, change every
glyph, and recolor every fourth row, respectively. Each frame also
changes the small field and marker used throughout the suite.

| ANSI sink workload | Instructions before | Instructions after | Reduction |
|---|---:|---:|---:|
| `wash` | 10,588,005 | 7,713,988 | 27.1% |
| `flip` | 9,826,401 | 7,133,596 | 27.4% |
| `stripe` | 4,208,814 | 3,223,984 | 23.4% |
| `loading` | 1,992,142 | 1,133,813 | 43.1% |
| `ring` | 2,594,660 | 1,573,514 | 39.4% |
| `field` | 16,983 | 13,839 | 18.5% |
| `modal` | 1,017,937 | 886,412 | 12.9% |

Cycles per draw changed by different amounts. For example, the drawer
used 11.5% fewer instructions and 0.6% more cycles. To measure PTY costs,
including writes and terminal backpressure, use `--terminal` instead.

### Replacing cached results

```sh
python3 scripts/bench-cpu.py --queries --runs 7
cargo bench -p rstui --bench apps
```

Each case fills a [resource cache](building-apps.md#limit-cache-growth)
with 100,000 integer keys and results, then times 1,000 batches. A read
batch visits 100 scattered keys. A hit batch also updates recency and
checks freshness. A replacement inserts one new key at capacity and
verifies that the correct old entry disappeared.

These are medians per batch on the M1 Pro from seven alternating trials
of the same `apps` benchmark on `8254b1b` and the indexed implementation.
The baseline used a hash map and selected the victim by scanning it.
The updated cache keeps a dense map and a tree of eligible indices.

| Batch | Previous instructions | Indexed instructions | Previous cycles | Indexed cycles |
|---|---:|---:|---:|---:|
| Read 100 results | 29,053 | 29,349 | 44,740 | 45,961 |
| Check 100 fresh keys | 46,082 | 37,740 | 36,276 | 59,347 |
| Replace one entry | 6,257,163 | 4,684 | 1,780,383 | 1,667 |

Replacement took 99.93% fewer instructions. A scattered lookup now has
an extra indirection. In both sets of seven trials the freshness check
used fewer instructions but more cycles. The read-only instruction
count varied from 4% lower to 1% higher. All three indexed cases used
zero allocations after the fill. The [eviction tests](../crates/rstui-data/tests/eviction.rs)
compare each replacement against a full scan after 36,000 mixed edits,
including removals, cancellations and changes in timestamp order.

#### Repeated reads of visible rows

For a screen displaying the same 100 keys out of 100,000, `--queries`
also measures [mounted observers](building-apps.md#follow-a-resource-while-its-screen-is-active).
All four cases use the same keys. An observer checks its position against
the current key before each read. It falls back to a hash lookup after
an eviction or move. The following medians are per 100 rows over seven
M1 Pro runs. The focus case includes a focus loss and regain per row.

| Case | Instructions | Cycles |
|---|---:|---:|
| `fixed` · read by key | 26,765 | 7,614 |
| `watch` · read through an observer | 12,144 | 1,839 |
| `active` · check freshness by key and record access | 32,165 | 9,461 |
| `focus` · check freshness through an observer and record access | 25,646 | 3,681 |

Only the entries visible on the screen need observers. These results
apply to repeated reads of a stable window. The separate `read` and
`hit` workloads visit a different set of keys in each batch.

### Live query dependencies

`python3 scripts/bench-cpu.py --queries --runs 5` also runs a graph of
4,096 rooms. Each room has a source, two dependent queries and a result
that needs both. The [application benchmark](../crates/rstui/benches/apps.rs)
first loads all 16,384 keys. It then processes 1,000 events, choosing a
different room at each step. The M1 Pro comparison used the same locked
dependencies, workloads and concurrency limits on both versions. Five
trials alternated the order of the two builds. These are median instructions
per event, including checks on delivered data. No terminal drawing or
network I/O is involved.

| Event | At `e7e7e67` | With indexed dependencies | Reduction |
|---|---:|---:|---:|
| Update a final result | 4,919,409 | 703 | 99.99% |
| Cancel a pending load, insert a newer value, reject the late reply and finish its three dependents | 9,853,557 | 7,090 | 99.93% |
| Switch to one other room and resolve its cached result | 973,845 | 2,469 | 99.75% |
| Recheck all 16,384 results | 4,902,401 | 3,334,902 | 31.97% |

The old first load allocated 49,169 times, including cache growth and
cancellation state. With graph slots and cancellation signals reserved,
the first fill and all four measured loops allocated zero bytes. The branch
case starts 16 requests at once and completes each group in reverse order.
The other cases use one worker. Reservation at setup costs memory in
proportion to the registered key count and chosen concurrency. The test
uses integer keys and values. See [loading related data](building-apps.md#load-related-data-in-parallel)
for the trade-offs.

The [planner comparison](../crates/rstui-data/src/query_graph/tests.rs)
checks the incremental path against a full dependency walk after each
of 8,000 operations. It includes shared inputs, hidden results, timeouts
on freshness, cancelled work, errors and out-of-order replies.

### Full-screen text and jumps into a long log

```sh
python3 scripts/bench-cpu.py --text --size 400x120 --runs 5
```

The memory and ANSI sink cases both redraw 120 rows of 400 ASCII
characters with a changing label and marker. Rows repeat to isolate
text preparation, clipping, painting and diff costs. The log uses an
index of borrowed lines and changes its starting row from 9,000 through
9,999. Preparing the text and index is outside the timed loop. The
figures are median instructions per complete frame on the M1 Pro,
comparing the same workload on `537100c` and the optimized code.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Paragraph, memory | 2,527,189 | 540,982 | 78.6% |
| Styled labels, memory | 1,365,009 | 463,547 | 66.0% |
| Word wrap, memory | 6,136,712 | 1,423,734 | 76.8% |
| Log jump, memory | 6,486,684 | 480,831 | 92.6% |
| Paragraph, ANSI sink | 4,161,902 | 2,176,054 | 47.7% |
| Styled labels, ANSI sink | 3,000,428 | 2,100,025 | 30.0% |
| Word wrap, ANSI sink | 7,772,425 | 3,062,753 | 60.6% |
| Log jump, ANSI sink | 8,122,874 | 2,118,770 | 73.9% |

### One-row moves in a long document

```sh
python3 scripts/bench-cpu.py --documents --size 400x120 --runs 5
```

This compares the ordinary transparent view with the same view using
[`render_opaque` and a row cache](building-apps.md#reuse-rows-in-an-opaque-pane).
Each process prepares 10,000 Markdown tasks or 2,500 split diff hunks.
The viewport moves one row at a time and reverses direction every 32
frames. Both variants include a complete draw. The ANSI sink enables
full-width scroll regions. The memory variant presents to `TestBackend`.

| View at 400×120 | Ordinary instructions/frame | Opaque instructions/frame | Reduction |
|---|---:|---:|---:|
| Markdown, memory | 306,893 | 126,493 | 58.8% |
| Split diff, memory | 723,234 | 456,408 | 36.9% |
| Markdown, ANSI | 762,573 | 172,238 | 77.4% |
| Split diff, ANSI | 2,331,769 | 383,093 | 83.6% |

These are medians of five runs of 1,000 frames each on the M1 Pro at `6e02773`.
The cache tracks styled padding. It can skip blank columns only when
the destination already has the required background. That matters on
wide terminals with short lines. A full-width raster still has to move
all its cells. In memory, the split diff used fewer instructions,
but cycles per frame went from 164,885 to 167,850.

A separate PTY replay of the reader with one frame at startup and 120
arrow keys produced 706,827 bytes at `13e0009`. With the cache and
full-width scroll detection it produced 110,481 bytes. The detector
varies the sampled columns by row to catch fixed-position counters.
Samples select an optimization. Every region without an exact reuse
proof still gets a cell comparison. Enabling left and right margins on
a compatible terminal reduced output to 81,801 bytes.

#### Mixed-width gallery pages

One horizontal rule can occupy the full 374-column document inside
the 400×120 gallery. Most paragraphs are much shorter. The row cache
now checks how much of each line differs from the base cell, including
styled spaces. On a sparse page with an intact or repairable background,
the cache copies only those prefixes if they need less than half of
the rectangular transfer. Clipping, dense text and unrelated backgrounds
keep the rectangular copy.

Five runs per build, alternating order on an M1 Pro, compared the
gallery's 1,000 measured scrolls with `bfaa82b`. The middle values are
instructions per frame from `scripts/bench-cpu.py`. FPS was measured
separately without the counter handshake.

| Gallery Markdown | Before | After | Median unpaced fps, before → after |
|---|---:|---:|---:|
| Memory | 804,419 | 745,947 | 10,174 → 11,990 |
| PTY | 1,307,203 | 1,248,740 | 7,985 → 9,090 |
| PTY with column margins | 1,188,326 | 1,130,001 | 8,950 → 10,314 |

On pages with uniformly short lines, the previous rectangular copy
already skipped unused columns. The Markdown and split diff windows
above stayed within 0.5% of the earlier instruction counts in memory
and with ANSI. A separate replay checked every glyph and
style against the earlier renderer for 1,101 frames per run at 400×120,
317×97 and 240×80 with the default output, column margins and margins
plus repeat characters.

### Long rows, editing and syntax highlighting

```sh
python3 scripts/bench-cpu.py --strips --size 400x120 --runs 5
python3 scripts/bench-cpu.py --source --size 400x120 --runs 5
```

These numbers are median instructions per frame on an M1 Pro, measured
over five processes with 1,000 draws each. The first four workloads use
`chart_cpu`, including buffer reset. The comparison runs the same harness
against `96169da` and the updated widgets. Each strip fills a screen
of rows. A stat card uses four rows, including a trend and a sparkline.
The agenda starts 300 rows into 512 events with long names and locations.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Sparkline | 3,608,677 | 1,167,200 | 67.7% |
| Stat panels | 1,064,959 | 431,032 | 59.5% |
| Segmented tabs | 4,402,576 | 2,646,464 | 39.9% |
| Agenda | 2,455,965 | 493,643 | 79.9% |

The source workloads include a complete `Terminal::draw`. The in-memory
cases use `TestBackend`. The ANSI cases encode changes to a sink. Both
reuse a loaded model. They measure the cost of repainting a view while
the source stays fixed. The baseline precedes changes to editor rows,
syntax colors, horizontal borders and the preview's background.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Plain editor | 7,986,654 | 671,132 | 91.6% |
| Editor after 10,000 lines | 7,984,471 | 676,915 | 91.5% |
| Editor with per-character colors | 10,663,579 | 1,776,957 | 83.3% |
| Highlighted CodeBlock, scrolled on both axes | 2,838,212 | 1,065,432 | 62.5% |
| Kitchen sink A2UI editor and preview | 1,811,811 | 759,171 | 58.1% |
| Plain editor, ANSI | 9,617,870 | 2,306,254 | 76.0% |
| Editor after 10,000 lines, ANSI | 9,621,545 | 2,308,432 | 76.0% |
| Editor with per-character colors, ANSI | 12,480,682 | 3,599,789 | 71.2% |
| Highlighted CodeBlock, ANSI | 4,470,945 | 2,697,698 | 39.7% |
| A2UI editor and preview, ANSI | 4,975,171 | 3,921,886 | 21.2% |

Unwrapped plain text can jump straight to the first visible row.
Tabs, wrapping, selection, extmarks and non-ASCII prefixes retain
character-based layout. [Editor parity tests](../crates/rstui-code/src/editor.rs)
compare styled cells and cursor positions at clipped origins. The
[CodeBlock tests](../crates/rstui-code/src/code_block/tests.rs) check
both the foreground-only palette and styles with backgrounds or modifiers.

### Chart instructions on a full screen

```sh
python3 scripts/bench-cpu.py --charts --size 400x120 --runs 5 --csv target/charts.csv
```

The [chart driver](../crates/rstui-bench/examples/chart_cpu.rs) includes
clearing the buffer and drawing one chart at 400×120. It reuses prepared
data and render storage. The interval excludes terminal diffing, ANSI
output and the warmup. These are median instructions per frame over five
1,000-frame runs on an Apple M1 Pro. Both builds used the same driver.
For the baseline, the driver ran against the widget and core code at
`6ac3d8f`. Use `--bin-dir` with a previously built `chart_cpu` executable
to remeasure a baseline.

| Chart | Before | After | Fewer instructions |
|---|---:|---:|---:|
| Horizontal bullet | 8,548,066 | 239,774 | 97.2% |
| Vertical bullet | 8,671,342 | 239,533 | 97.2% |
| Pie | 5,333,189 | 448,699 | 91.6% |
| Donut | 4,206,614 | 379,210 | 91.0% |
| Sankey | 5,868,051 | 693,807 | 88.2% |

Bullet charts paint each visible interval once, then overlay the target.
Pie charts find wedge boundaries on each half of a row. Single-color
Sankey connectors use two bits per visible cell. Their horizontal runs
follow the same rounding rules as the pixel renderer. Tests compare
the optimized paths with cell-by-cell drawing, including partial clips.

### Row intersections for pie and donut charts

The four-slice chart now locates the two circle edges on each row
geometrically. For up to 16 slices it intersects the wedge boundaries
with the row in left-to-right order, then tests the nearest cell center
using the original angle comparison. The horizontal axis and larger sets
of slices keep the angle search. The [scalar reference tests](../crates/rstui-widgets/src/pie_chart.rs)
include clipped rims, empty slices, nearly equal boundaries, extreme
weights and rays passing through a cell center.

Seven alternating runs of 1,000 frames each on the M1 Pro with Rust
1.100.1 gave these medians at 400×120. Compare `--charts` with
`--draw` to include a framed donut, its background and terminal
diff. The ANSI test encodes to a sink.

| Workload | Previous instructions | New instructions | Reduction | Previous cycles | New cycles |
|---|---:|---:|---:|---:|---:|
| Pie and buffer reset | 454,847 | 246,863 | 45.7% | 237,731 | 83,522 |
| Donut and buffer reset | 383,497 | 227,027 | 40.8% | 207,876 | 71,697 |
| Framed donut, memory | 768,452 | 615,123 | 20.0% | 340,973 | 210,933 |
| Framed donut, ANSI | 1,570,687 | 1,415,509 | 9.9% | 432,462 | 290,424 |

### Bars, distributions and points

```sh
python3 scripts/bench-cpu.py --shapes --size 400x120 --runs 5 --csv target/shapes.csv
```

These measurements use the same conditions as the chart driver above,
with a baseline built against `513c13d`. They include the cost of clearing
all 48,000 cells. The scatter case mixes Braille and half-block markers.

| Chart | Before | After | Fewer instructions |
|---|---:|---:|---:|
| Funnel | 1,439,917 | 193,117 | 86.6% |
| Vertical bars | 2,340,635 | 217,378 | 90.7% |
| Horizontal bars | 2,265,863 | 209,836 | 90.7% |
| Vertical waterfall | 1,824,855 | 205,330 | 88.7% |
| Horizontal waterfall | 1,896,224 | 200,429 | 89.4% |
| Vertical violin | 1,405,700 | 295,335 | 79.0% |
| Horizontal violin | 1,523,090 | 409,935 | 73.1% |
| Scatter | 1,364,972 | 618,523 | 54.7% |

Bars separate the solid interior from a fractional edge. The waterfall
computes its cumulative range in one pass and draws the visible steps in
a second pass without storing intermediate spans. Horizontal violins
sample a strip of columns once, then skip empty runs and paint solid runs
together. The tests compare cropped and complete output at screen edges.

### Stacked and grouped bars

The `--shapes` driver above also measures five categories with three
segments per category. Both orientations share the label slots, clipped
bar bounds and eighth-cell rounding with hit testing. Each band fills
one rectangular region and its fractional edge. The grouped layout
keeps the source count at full precision even for 65,536 segments.
[The interaction check](../scripts/components/bar_hits.rs) alternates
stacked and grouped views, rotates the axes and checks point targets
on three charts with zero allocations from the first draw.

These are median instructions per draw across five alternating runs
of 1,000 frames on the M1 Pro at 400×120, including buffer reset.

| Layout | Before | After | Change |
|---|---:|---:|---:|
| Individual, vertical | 217,844 | 217,760 | within 0.1% |
| Individual, horizontal | 209,322 | 209,331 | within 0.1% |
| Stacked, vertical | 2,547,510 | 228,821 | -91.0% |
| Stacked, horizontal | 2,432,785 | 224,432 | -90.8% |
| Grouped, vertical | 1,315,515 | 199,850 | -84.8% |
| Grouped, horizontal | 1,183,188 | 184,506 | -84.4% |

### Histograms and heatmaps

In the same `--shapes` suite the heatmap scans the input once for the
range, clips by row and writes each visible run into the buffer. For
a histogram the bars share the rectangular fills above. Only a chart
with percentile markers needs a cumulative distribution. These are
median instructions per draw, including buffer reset, across five
alternating 1,000-frame runs at 400×120 on the M1 Pro.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Eight buckets, p50 and p90 | 2,252,030 | 224,918 | 90.0% |
| 48,000 readings, shade ramp | 6,867,800 | 1,358,012 | 80.2% |
| 48,000 readings, RGB | 8,415,613 | 2,466,973 | 70.7% |
| 6,000 readings, eight columns per value, RGB | 3,662,512 | 888,305 | 75.7% |

The [component checks](../scripts/components/distributions.rs) also
time full terminal draws with both dense ramps and a separate histogram
of 100 large buckets. The pointer probe exercises fractional bars, chart
labels, percentile markers and padding in a short row.

### Repeated readings and color fills

A dense one-cell heatmap with a short range can reuse a palette of
1,024 entries on the stack. Integer count grids use this path. A short
sample avoids setup for continuous data. Every lookup checks the actual
reading, so mixed input preserves exact interpolation. These measurements
compare the `--shapes` workloads with the row renderer at `d8a329c`.
The floating-point workload uses signed values with fractional parts.
The table reports median instructions per draw, including buffer reset,
over five alternating 1,000-frame runs on the M1 Pro at 400×120.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| 48,000 counts, shades | 1,356,096 | 1,095,182 | 19.2% |
| 48,000 counts, RGB | 2,467,489 | 1,108,368 | 55.1% |
| 48,000 fractional readings, RGB | 2,466,410 | 2,225,807 | 9.8% |
| 6,000 wide blocks, RGB | 888,129 | 858,307 | 3.4% |

The `--charts` driver measures the same buffer reset and draw loop for
plain color changes and weighted tiles. Cell color writes run in groups
of four with a short remainder. The [reference test](../crates/rstui-core/src/buffer.rs)
checks all offsets and remainders against individual cell patches.
The table isolates that change on the same corrected treemap layout.
The older layout used raw weights as screen areas in its aspect ratio
calculation, so changing units could change the layout. It measured
488,404 instructions on this input.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Eight tiles, inset by one cell | 537,336 | 232,477 | 56.7% |
| Solid background | 533,784 | 206,940 | 61.2% |
| Foreground and background | 774,114 | 206,663 | 73.3% |
| Background in 14-column strips | 663,194 | 383,946 | 42.1% |

### Flow and cumulative charts

The Sankey layout previously allocated counters for every column
through the highest ID and scanned every node for each column.
It now groups only the populated columns while preserving input order
and spacing. With five nodes and four links, the `--charts` driver
measured these instructions per draw before and after the layout change,
using the same procedure as above.

| Workload | Before | After | Reduction |
|---|---:|---:|---:|
| Columns 0, 1 and 2 | 639,695 | 606,397 | 5.2% |
| Columns 0, 32,767 and 65,535 | 5,552,593 | 607,074 | 89.1% |

The [flow check](../scripts/components/flow_charts.rs) changes link
counts on a 64-node diagram, lays out 40 tiles and a waterfall, resolves
pointer targets and draws all three together. Stack and waterfall scales
use wide totals and integer rounding through the fractional edge. The
extra precision changed instructions by less than 0.3% in each orientation
on the `--shapes` inputs.

### Canvas layers and pixel rows

```sh
python3 scripts/bench-cpu.py --pixels --size 400x120 --runs 5 --csv target/pixels.csv
```

The layer cases write different colors into the two halves of each cell.
The sparse case visits every 191st cell at twelve different offsets, one
layer per offset. The dense case writes 96,000 pixels in a single layer.
The driver also exercises two existing widgets that use single-color
coverage. These are median instructions per frame including buffer reset
over five 1,000-frame runs on the same M1 Pro, with a baseline built
against `98facc5`.

| Workload | Before | After | Fewer instructions |
|---|---:|---:|---:|
| Twelve sparse layers | 5,676,926 | 729,540 | 87.1% |
| One dense layer | 14,733,927 | 2,947,017 | 80.0% |
| Scatter | 618,512 | 602,527 | 2.6% |
| Sankey | 698,261 | 639,070 | 8.5% |

On the same build, drawing a prepared RGB surface took 3,875,297
instructions with individual `paint_pixel` calls and 2,119,798 with
`paint_row` (45.3% fewer). Both consume the same 240 rows of 400 samples.

The dense layer also dropped from 2,130,997 to 514,414 cycles per frame.
Independent upper and lower coverage words let the processor mark both
halves in parallel. In an intermediate build with interleaved bits, the
dense layer had a slightly lower instruction count (2,857,546) but took
832,495 cycles. Each update had to wait for a write to the same word.

The mixed-color path trades storage for fewer writes. It keeps a pair
of colors per visible cell and a two-bit coverage mask. The old path
stored one optional lower color and one bit. At 400×120, the new path
uses 96,000 color slots and 1,500 mask words. Reuse
[`CanvasPixels`](widgets/charts.md#canvas) or a render cache. Single-color
drawing at this size only needs the mask and fits inline.

A second comparison on the same machine pairs the two coverage words
for each 64 cells and borrows both colors while resolving a cell. These
are medians from five runs against the previous implementation. The new
`mixed_dense` case matches the component suite, including its scalar pixel
writes. The twelve sparse layers cost 2.6% more instructions in this
version. The dense paths saw the largest reductions.

| 400×120 workload | Instructions before | Instructions after | Cycles before | Cycles after |
|---|---:|---:|---:|---:|
| Twelve sparse layers | 729,186 | 747,858 | 169,952 | 190,733 |
| Dense layer | 2,947,894 | 2,624,143 | 541,059 | 497,842 |
| Mixed dense | 2,757,920 | 2,372,608 | 564,260 | 511,929 |
| Single color, dense | 1,009,881 | 1,014,684 | 406,715 | 416,205 |
| Prepared RGB pixels | 3,878,318 | 3,488,954 | 940,019 | 876,564 |
| Prepared RGB rows | 2,119,883 | 1,830,906 | 360,955 | 293,350 |

### Filled plots and overlays

```sh
python3 scripts/bench-cpu.py --plots --size 400x120 --runs 5 --csv target/plots.csv
```

The driver feeds 4,096 points to a filled series, a band and a combined
plot with both fills, a line and two rules. Each run measures clearing and
rendering 1,000 frames. These are median instructions per frame from five
runs on an Apple M1 Pro. The baseline was the first local Plot implementation
before merging overlapping column runs and skipping repeated line cells.

| Plot | First implementation | Optimized | Fewer instructions |
|---|---:|---:|---:|
| Area | 10,284,301 | 1,426,173 | 86.1% |
| Band | 4,458,025 | 1,193,158 | 73.2% |
| Overlay | 15,756,684 | 3,164,184 | 79.9% |

[Generated comparisons](../crates/rstui-widgets/src/plot/tests.rs) check
the optimized fill against per-sample and per-column interpolation with
duplicates, reversed coordinates, gaps and different viewport sizes.

The same `--plots` command measures prepared data layers. The following
five-run medians include buffer clearing and rendering at 400×120. The
local baseline clipped and marked damage for each separate run of cells.
The optimized path does this once per occupied row and patches the same
glyphs and styles within that row. The [clipping tests](../crates/rstui-widgets/src/plot/region.rs)
compare the two implementations on nonzero origins and partially visible
surfaces. Building the geometry is an update cost outside this measurement.

| Prepared layer | Instructions per frame before | After | Reduction |
|---|---:|---:|---:|
| 8,192 sites with boundaries and links | 1,629,917 | 561,775 | 65.5% |
| Hex bins at three-column pitch | 1,592,349 | 632,575 | 60.3% |
| 10,000-node sunburst | 2,216,961 | 822,296 | 62.9% |

#### Line, point and area coverage

After `514be12` the same M1 Pro ran five trials of 1,000 frames at
400×120 for each workload. `--strips` includes the radar and cloud cases.
`--plots` includes the last three cases. Each trial includes clearing
the buffer. Projection and collision handling for the cloud happen before
the draw. The cloud case also paints 128 arrows and a 1,024-point ridge.

| Median instructions per frame | Before | After | Reduction |
|---|---:|---:|---:|
| Five-axis radar, four rings and two series | 1,491,633 | 859,279 | 42.4% |
| 8,192 dots with variable radii | 1,861,578 | 1,035,535 | 44.4% |
| Filled area | 1,433,987 | 1,306,018 | 8.9% |
| Ribbon | 1,188,426 | 1,062,906 | 10.6% |
| Combined area, ribbon, line and rules | 3,164,631 | 2,909,155 | 8.1% |

[Braille lines](../crates/rstui-widgets/src/canvas.rs) group consecutive
dots in a cell while retaining screen-order color priority. A prepared
[dot layout](../crates/rstui-widgets/src/plot/cloud.rs) clips a single slice
per visible row and preserves gaps between runs. Ribbons reuse projected
columns across adjacent segments. The [plot tests](../crates/rstui-widgets/src/plot/tests.rs)
cross-check cells against hit tests and compare filled bands with a
per-column reference.

#### Dense chart columns

When many observations map to one terminal column, the [ribbon
renderer](../crates/rstui-widgets/src/plot/marks.rs) now merges overlapping
intervals before rounding them to rows. It still interpolates between two
observations on opposite sides of a column center and leaves gaps between
disjoint spans. The [buffer](../crates/rstui-core/src/buffer.rs) clips
a column once and applies a common style down its length. The same code
handles one-cell rules.

Five more `--plots` trials of 1,000 frames each compared `34cc250` with
these changes at 400×120 on the M1 Pro. Counts include clearing the buffer.

| Median instructions per frame | Before | After | Reduction |
|---|---:|---:|---:|
| Filled area | 1,308,420 | 846,285 | 35.3% |
| Ribbon | 1,065,159 | 772,898 | 27.4% |
| Combined area, ribbon, line and rules | 2,910,609 | 2,114,843 | 27.3% |
| Nearest-site regions | 561,722 | 553,585 | 1.4% |
| Hex bins | 632,669 | 618,865 | 2.2% |
| Sunburst | 822,322 | 799,068 | 2.8% |

The combined case used a median 534,107 CPU cycles per frame, down
from 661,027. The small instruction savings on regions and sunbursts
did not reduce median cycles in this run.

### Moving service graph

```sh
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui --bench apps -- --network
python3 scripts/bench-cpu.py --network --size 400x120 --runs 7
```

The [network example](../crates/rstui/examples/network.rs) connects 128
nodes and moves one pinned node along a circle. Each sample includes the
reducer, physics, optional Voronoi boundaries and full in-memory terminal
draw. The allocator measures 1,000 updates after 100 warmup frames.

| 400×120 on an M1 Pro | Instructions before | Instructions after | Cycles before | Cycles after |
|---|---:|---:|---:|---:|
| Nodes and links | 853,269 | 648,160 | 345,768 | 314,084 |
| With Voronoi boundaries | 4,224,763 | 1,545,538 | 1,334,174 | 717,039 |

These are per-frame medians across seven alternating trials of the same
workload with the plotting code at `9aa9baa` and with the optimizations.
For shallow lines, each intersected row gets a single clipped run with
the same tie rules as plotting one cell at a time. In a sparse mesh the
renderer compares adjacent rows of intervals, skipping sites that cannot
win in a row. Dense meshes use the two-pass distance transform. Both use
32-bit ownership indices, saving 192,000 bytes per 400×120 grid on 64-bit
systems. Source IDs stay 64-bit and input indices keep their native width.

[Mesh tests](../crates/rstui-widgets/src/plot/mesh_tests.rs) compare every
owner and boundary with a cell scan, including ties, resize and coordinates
near the `u16` limit. [Line tests](../crates/rstui-widgets/src/plot/tests.rs)
compare both traversal directions, clipped endpoints and patched styles.

The release app benchmark at 400×120 measured 11,524 fps for nodes and
links (137 µs p99) and 4,782 fps with boundaries (264 µs p99). Both
1,000-frame runs used zero heap allocations and zero growth bytes.
Running the CPU driver separately gave medians of 643,585 and 1,532,756
instructions per frame over five trials of that build.

### Live telemetry with a linked table

```sh
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui --bench apps -- --telemetry
python3 scripts/bench-cpu.py --telemetry --size 400x120 --runs 5
```

The [live workload](../crates/rstui/examples/telemetry.rs) retains two
100,000-point streams. It pushes 64 pairs per frame, samples the latest
50,000 pairs by terminal column and updates the table. The end-to-end
measurement includes the in-memory terminal draw. The sampling counter
isolates projection and table updates on a fixed data range. Each CPU
number is the median instructions per frame of five 1,000-frame runs
on the same Apple M1 Pro.

| Stage | Binary searches | Checked interpolation | Reused boundaries |
|---|---:|---:|---:|
| Ingest 64 pairs | 147,335 | 147,784 | 150,488 |
| Sample and update selection | 908,381 | 499,027 | 400,000 |
| Ingest, project and draw | 2,648,387 | 2,240,186 | 2,145,926 |

Checking the spacing costs a little on insertion. The retained pixel
boundaries reduce total instructions by 19.0%. A change in spacing,
domain shape, width or sample count invalidates the optimization.
The [reference test](../crates/rstui-widgets/src/plot/tests.rs) checks
a moving window across timestamp gaps, wrap, resizes and reversed axes.

The [batch API](building-apps.md#keep-peaks-while-sampling) validates
the whole input slice before modifying the ring. It rebuilds index
ranges together for each contiguous run. Sampling now keeps the minimum
and maximum values alongside their positions during each lookup. On the same M1 Pro the following
comparison uses `7cc8a08` for the serial version and the new implementation
with both optimizations. The second and third columns count instructions
per operation, with five trials per stage. The data-only sampling run
does not include terminal drawing.

| Stage | Serial | Batched | Reduction | Batched p50 (µs) | Batched p99 (µs) |
|---|---:|---:|---:|---:|---:|
| Insert 64 pairs | 151,456 | 35,537 | 76.5% | 2.62 | 12.33 |
| Update the projection | 400,805 | 268,472 | 33.0% | 64.08 | 92.21 |
| Draw to memory | — | — | — | 129.29 | 166.46 |
| All three together | 1,935,897 | 1,693,473 | 12.5% | 195.92 | 271.50 |

The time columns are medians of seven replays with 500 frames each and
12 warmups. Each replay measured two rolling 100,000-point series and a
linked table at 400×120. Together these ran at a median 4,558 fps
with zero allocation calls. The highest end-to-end p99 was 618 µs.
The optional gate checks the mean and p99 of each stage and the whole
frame independently.

Before batching, five 500-frame unpaced runs after warmup reported 3,225–3,655 fps
(median 3,598) and 355–604 µs p99 at 400×120, with zero allocations and
zero growth bytes. These are local processing times. Earlier runs under
heavier host load had longer wall-clock tails, so compare instructions
and repeat the timing on the target machine.

### Calendar instructions on a full screen

```sh
python3 scripts/bench-cpu.py --calendar --size 400x120 --runs 5 --csv target/calendar.csv
```

The same driver and timing boundaries as the chart test give these median
instructions per frame on an Apple M1 Pro. The baseline uses the same event
slices and driver against `d181d55`. The week covers five working days.

| Calendar | Before | After | Fewer instructions |
|---|---:|---:|---:|
| Day | 536,629 | 253,643 | 52.7% |
| Week | 3,167,835 | 289,966 | 90.8% |
| Month | 228,648 | 180,428 | 21.1% |
| Day with 1,024 overlaps | 14,361,294 | 1,674,724 | 88.3% |

The renderer fills event rectangles in spans and retains source positions
while packing events. A tree of lane end times finds the first available lane
in logarithmic time. The [parity tests](../crates/rstui-widgets/tests/calendar_layout.rs)
check that the assigned lanes match a simple linear scan.

A follow-up run on the same Mac used `38db6f1` and the expanded calendar
driver for both builds. The month view counts range boundaries and skips
days that have filled their chip rows. Clocks write the digits directly
into a seven-byte label. The trip test uses 2,048 overlapping events of
one to eight days. The booking test uses 512 meetings with long titles.

| Calendar | Before | After | Fewer instructions |
|---|---:|---:|---:|
| Month with bookings | 2,053,018 | 589,629 | 71.3% |
| Month with trips | 3,423,309 | 655,792 | 80.8% |
| Day with 1,024 overlaps | 1,674,635 | 1,185,180 | 29.2% |
| Month with five events | 180,758 | 171,757 | 5.0% |

### Ordered table windows

```sh
python3 scripts/bench-cpu.py --windows --runs 5
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui --bench apps -- --activity
```

Each of 1,000 queries returns 4,096 rows with four records per
timestamp. The benchmark checks the length and the original row numbers at
both ends. All three workloads allocate zero bytes after warmup. Median
macOS counters per lookup across five runs on an M1 Pro were

| Method | Source rows | Instructions | Cycles |
|---|---:|---:|---:|
| `Predicate::Between` scan | 100,000 | 14,375,876 | 2,215,786 |
| `SortKey::sorted_rows` and `project_window` | 100,000 | 2,030 | 693 |
| Same ordered lookup | 1,000,000,000 | 3,473 | 1,119 |

A scan works in any order. The two binary searches require a source
already ordered by the key. They skip rows outside the requested range
and the implicit projection keeps just the endpoints. These counters
exclude rendering, creating the source, indexing it and reading from disk.

The [activity example](building-apps.md#filter-a-sorted-event-log) also
tests the complete input, update and draw path on a 400×120 memory
terminal. At `fdb9832`, across 1,700 actions including the first draw, hour
filters, date edits and jumps to either end of the log, it averaged
68.50 µs (14,599 FPS) with a p99 of 215.83 µs and zero allocations.
Application setup and terminal construction precede the measurement.

### Compact row selection

`RowRanges` stores half-open ranges of original source indices.
[The regression probe](../scripts/components/ranges.rs) selects all
one billion entries, toggles a single record and clears a 10,000-row
window 100 times in succession, including two complete 400×120 draws
per iteration. Two reserved runs suffice. The probe also alternates
between checking and unchecking 5,000 discontiguous rows after a filter
and descending sort. It checks zero allocations starting at the first
contiguous update and after warming the scattered projection.

The activity benchmark adds the same interactions to jumps, date and
hour filters. The 2,100 input and draw pairs took 93.91 µs on
average (10,648 FPS) and 394.50 µs at p99. The counter recorded zero
allocations and zero growth bytes from the first frame.

### Interactive table queries

```sh
RSTUI_CHECK_FRAMES=1 cargo bench -p rstui --bench apps -- --projection
python3 scripts/bench-cpu.py --tables --runs 5
```

The [application replay](../crates/rstui/benches/apps.rs) measures 500
actions per case after eight warmups on 10,000 four-column records.
The update clock runs from changing the query through availability of
the borrowed rows. Total time includes the complete 400×120 memory
terminal draw. It verifies row counts, first sort results and group
headers. The group case toggles both direction and one collapsed key.
The edit case replaces one cell and invalidates the cache. Every case
must report zero allocations and bytes. The optional timing gate applies
to each case's update and total times independently.

These are medians across five M1 Pro trials. Both latency columns per
stage use microseconds. Throughput includes drawing. The first view
builds the optional search index for the filter case. The sort case
changes the last sort direction on an already sorted table.

| Action | Update p50 | Update p99 | Total p50 | Total p99 | Frames/s |
|---|---:|---:|---:|---:|---:|
| Indexed filter | 148.4 | 186.5 | 195.8 | 270.2 | 5,144 |
| Reverse and collapse a group | 16.5 | 19.3 | 63.9 | 80.9 | 15,528 |
| Reverse the second key | 140.3 | 191.6 | 197.5 | 287.0 | 5,025 |
| Cache hit | 0.04 | 0.08 | 40.7 | 56.4 | 24,041 |
| Edit one cell | 9.7 | 13.7 | 55.1 | 78.1 | 18,025 |

The sort case varied most. Across the five trials its total p99 ranged
from 209 µs to 1,778 µs. Every trial averaged less than 273 µs per query
and draw. Rerun on a quiet host when checking the 1 ms budget.

The [CPU replay](../crates/rstui-bench/examples/chart_cpu/projection.rs)
counts retired instructions per query, buffer reset and redraw. Grouping
reverses 64 queues. Sorting alternates the second direction. A cache hit
reuses a filtered, grouped and sorted result. The baseline used owned
results from `project` and `project_cached`. Rebuilding uses
`DataProjection` and fresh reads. The cache can reuse group membership,
reverse keys while preserving ties, and borrow results on a hit.
For filters, its optional 24-byte index per row skips impossible matches.
The table shows medians of three baseline and five current trials, each
with 1,000 operations. The percentage compares the owned and cached paths.

| Query | Owned result | Rebuild | Reuse cached data | Reduction |
|---|---:|---:|---:|---:|
| Filter | 25,461,167 | 5,223,967 | 2,512,744 | 90.1% |
| Group | 8,323,583 | 3,788,289 | 644,354 | 92.3% |
| Sort | 31,382,291 | 6,613,954 | 2,255,761 | 92.8% |
| Cache hit | 548,109 | — | 432,849 | 21.0% |

Call `clear` after changing the data, even when the row count and memory
address stay the same. The [table guide](widgets/forms-and-data.md#reusing-a-table-projection)
shows how to keep projections current.

### Virtual table instructions on a full screen

```sh
python3 scripts/bench-cpu.py --tables --size 400x120 --runs 5 --csv target/tables.csv
```

The [driver](../crates/rstui-bench/examples/chart_cpu.rs) paints a viewport
near row 400,000 of a million-row source, with pinned edges and partial
selection. It includes clearing the buffer. Each entry is median instructions
per frame in five 1,000-frame runs on an M1 Pro. Both builds used the same
driver, with the baseline renderer from `269997f`.

| Table | Before | After | Fewer instructions |
|---|---:|---:|---:|
| Numeric | 3,901,192 | 1,037,434 | 73.4% |
| Sheet with merged cells and editor | 3,983,562 | 1,112,302 | 72.1% |
| Two-cell columns | 11,628,246 | 2,946,148 | 74.7% |
| Text | 2,848,070 | 1,182,079 | 58.5% |

Ordinary rows reuse up to 256 projected column positions on the stack.
Wider windows, trees and rows with merged cells or a text editor use the
general iterator. Integers write just the visible digits. Text checks at
most a cell's visible prefix for an ASCII fast path. [Parity tests](../crates/rstui-widgets/src/virtual_table/tests.rs)
compare styles, symbols, partial clips, selections and pins across both paths.

### Historical comparison with 4cca62c

In a separate comparison, five runs alternated the order of the original
and optimized engines at 284×92 before the addition of the pin shortcut.
The original used the same example
drivers with a literal 1 ms interval and a full redraw in place of
`Frame::reuse_region`. Both builds processed the same inputs. The chat
application is new. These results compare the engines running that app.

| Median per workload | Distributed chat | Kitchen sink Markdown |
|---|---:|---:|
| In-memory fps, original → early optimization | 8,455 → 23,528 | 4,279 → 5,359 |
| Unpaced PTY fps, original → early optimization | 6,053 → 11,777 | 1,584 → 2,003 |
| PTY allocation calls/frame | 4.29 → 0 | 1,482.13 → 0 |
| Headless instructions/frame | 2,067,303 → 482,892 (−76.6%) | 4,085,107 → 3,365,544 (−17.6%) |
| Headless cycles/frame | 371,588 → 142,888 | 767,035 → 589,756 |

### Historical allocation baseline

The original runtime comparison below used a 160×48 grid. It is included
to explain the changes to the workloads. Use the full-screen results above
for throughput and CPU costs. See the [complete widget profile](component-performance.md)
for draws without the shared cache and the remaining allocation sites.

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
target/release/examples/chat --unpaced --pin
target/release/examples/chat --unpaced --pin-hot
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

For split views the pinned transcript prevents a full-width scroll.
The Unix truecolor backend can group disjoint ASCII runs by style inside
a synchronized update. For 113 visible messages in each pane, repainting
short gaps between cells of the same style further reduced output from
12,251,871 to 11,013,175 bytes over 1,101 updates.
Use `--verify-screen` to compare every frame and its styles with ordinary
ordered diffs on the same workload.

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
| `RSTUI_BENCH_SIZE` | `400x120` | Headless grid in columns × rows, minimum 80×24 and at most a million cells |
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
**400×120** (48,000 cells). Run `cargo xtask bench --list` for the full list.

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
