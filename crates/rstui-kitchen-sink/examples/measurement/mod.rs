//! Common finite playback for the two application benchmarks. The real app
//! still updates and draws each step. The driver supplies repeatable inputs
//! in place of the interactive app's timer and keyboard events.

use rstui_devtools::alloc::{CountingAllocator, HeapCounters};

use rstui_runtime::{App, Cmd, Event, FRAME_BUDGET, Frame, FrameMetrics, FrameObserver, Harness};
use std::time::{Duration, Instant};

#[path = "../../../rstui-bench/src/screen.rs"]
pub(super) mod screen;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

const WARMUP: u32 = 100;
const FRAMES: u32 = 1000;

struct Playback<A> {
    app: A,
    advance: fn(&mut A, u32),
    period: Duration,
    steps: u32,
}

enum Step {
    Advance,
    Stop,
}

impl<A: App> App for Playback<A> {
    type Message = Step;

    fn tick_rate(&self) -> Option<Duration> {
        Some(self.period)
    }
    fn on_tick(&self) -> Option<Step> {
        Some(Step::Advance)
    }
    fn on_event(&self, event: Event) -> Option<Step> {
        event.as_key_press().map(|_| Step::Stop)
    }

    fn update(&mut self, step: Step) -> Cmd<Step> {
        if let Step::Stop = step {
            return Cmd::quit();
        }
        (self.advance)(&mut self.app, self.steps);
        self.steps += 1;
        if self.steps == WARMUP + FRAMES {
            Cmd::quit()
        } else {
            Cmd::none()
        }
    }

    fn view(&self, frame: &mut Frame<'_>) {
        self.app.view(frame);
    }
}

#[derive(Default)]
struct Meter {
    terminal_cpu: bool,
    seen: u32,
    start: Option<(Instant, HeapCounters)>,
    elapsed: Duration,
    heap: HeapCounters,
    work: Vec<Duration>,
    logic: Duration,
    view: Duration,
    flush: Duration,
}

impl FrameObserver for Meter {
    fn on_frame(&mut self, frame: &FrameMetrics) {
        if !frame.produced {
            return;
        }
        self.seen += 1;
        if self.seen == WARMUP {
            if self.terminal_cpu {
                terminal_checkpoint(b'S');
            }
            self.start = Some((Instant::now(), HeapCounters::read()));
        } else if let Some((start, before)) = self.start {
            self.elapsed = start.elapsed();
            self.work.push(frame.total);
            self.logic += frame.logic;
            self.view += frame.view;
            self.flush += frame.flush;
            self.heap = HeapCounters::read().delta(&before);
            if self.terminal_cpu && self.seen == WARMUP + FRAMES {
                terminal_checkpoint(b'F');
            }
        }
    }
}

pub(super) struct Report {
    pub(super) frames: u32,
    pub(super) seconds: f64,
}

pub(super) fn run<A: App>(
    app: A,
    period: Option<Duration>,
    advance: fn(&mut A, u32),
    marker: &str,
    check: bool,
) -> Result<Report, Box<dyn std::error::Error>> {
    let playback = Playback {
        app,
        advance,
        period: period.unwrap_or_default(),
        steps: 0,
    };
    let mut meter = Meter {
        terminal_cpu: period.is_some() && std::env::var_os("RSTUI_BENCH_PTY_CPU").is_some(),
        work: Vec::with_capacity(FRAMES as usize),
        ..Meter::default()
    };
    if period.is_some() {
        rstui_crossterm::run_app_with_observer(playback, &mut meter)?;
    } else {
        let size = screen::size();
        let mut h = Harness::new(playback, size.width, size.height);
        assert!(
            h.snapshot().contains(marker),
            "expected the {marker} screen"
        );
        // Let an external process read OS counters while this process
        // is blocked, excluding startup, warmup and teardown.
        let cpu = std::env::var_os("RSTUI_BENCH_CPU").is_some();
        while h.is_running() {
            h.tick();
            if cpu && meter.seen + 1 == WARMUP {
                checkpoint("start")?;
            }
            meter.on_frame(h.last_frame().unwrap());
        }
        if cpu {
            checkpoint("finish")?;
        }
    }
    let frames = meter.work.len() as u32;
    if frames == 0 {
        return Err("playback stopped before measurement".into());
    }
    let seconds = meter.elapsed.as_secs_f64();
    meter.work.sort_unstable();
    let p99 = meter.work[(frames - 1 - frames / 100) as usize];
    println!(
        "{frames} frames in {seconds:.3}s, {:.1} fps, {} allocation calls, {} bytes, p99 work {p99:?}, {} reallocations, {} deallocations",
        f64::from(frames) / seconds,
        meter.heap.allocs,
        meter.heap.bytes,
        meter.heap.reallocs,
        meter.heap.deallocs
    );
    println!(
        "Mean work per frame  update {:?}  view {:?}  flush {:?}",
        meter.logic / frames,
        meter.view / frames,
        meter.flush / frames
    );
    if period.is_none() {
        let size = screen::size();
        println!(
            "Grid {}×{} ({} cells)",
            size.width,
            size.height,
            u32::from(size.width) * u32::from(size.height)
        );
    }
    if check {
        if frames != FRAMES
            || meter.elapsed >= FRAME_BUDGET * frames
            || p99 > FRAME_BUDGET
            || !meter.heap.is_zero()
        {
            return Err("application frame budget exceeded".into());
        }
        println!("PASS {marker}");
    }
    Ok(Report { frames, seconds })
}

fn checkpoint(name: &str) -> std::io::Result<()> {
    use std::io::{Read, Write};
    println!("cpu {name}");
    std::io::stdout().flush()?;
    std::io::stdin().read_exact(&mut [0])
}

// The PTY driver redirects stderr to a separate control pipe. A short
// handshake here blocks the synchronous event loop while the parent reads
// process counters. The acknowledgment is consumed before polling resumes.
fn terminal_checkpoint(marker: u8) {
    use std::io::{Read, Write};
    let mut err = std::io::stderr().lock();
    err.write_all(&[marker]).expect("write CPU checkpoint");
    err.flush().expect("flush CPU checkpoint");
    let mut ack = [0];
    std::io::stdin()
        .read_exact(&mut ack)
        .expect("read CPU checkpoint");
    assert_eq!(ack, [marker]);
}
