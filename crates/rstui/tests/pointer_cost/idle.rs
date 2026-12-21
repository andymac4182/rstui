//! Wake a sleeping UI with a mouse motion and a producer burst together.
//! The controller and UI are polled by the same task, so the ordering is
//! deterministic even on an overloaded machine.

use super::*;
use tokio::sync::Notify;

const BURST: usize = 64;

struct Signals {
    report: Notify,
    painted: Notify,
    drained: Notify,
    trace: Mutex<Trace>,
}

struct Mouse<'a> {
    signals: &'a Signals,
    sent: usize,
}

impl AsyncEventSource for Mouse<'_> {
    type Error = Infallible;
    async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
        self.signals.report.notified().await;
        if self.sent == 3 * (WARMUP + REPORTS) {
            return Ok(None);
        }
        let kind = match self.sent % 3 {
            0 => MouseEventKind::Down(MouseButton::Left),
            1 => {
                let mut trace = self.signals.trace.lock().unwrap();
                trace.read = trace.queued.elapsed();
                MouseEventKind::Drag(MouseButton::Left)
            }
            _ => MouseEventKind::Up(MouseButton::Left),
        };
        let x = if self.sent % 3 == 0 { 10 } else { 30 };
        self.sent += 1;
        Ok(Some(Event::Mouse(MouseEvent::new(
            kind,
            Position::new(x, 60),
            KeyModifiers::NONE,
        ))))
    }
}

#[derive(Debug, Copy, Clone)]
enum Message {
    Pointer(MouseEvent),
    Data,
}

struct Panel<'a> {
    text: String,
    signals: &'a Signals,
    received: usize,
    cursor: Option<Position>,
}

impl App for Panel<'_> {
    type Message = Message;
    fn on_event(&self, event: Event) -> Option<Self::Message> {
        let Event::Mouse(mouse) = event else {
            return None;
        };
        Some(Message::Pointer(mouse))
    }
    fn update(&mut self, message: Self::Message) -> Cmd<Self::Message> {
        match message {
            Message::Pointer(mouse) => match mouse.kind {
                MouseEventKind::Down(_) => self.cursor = Some(mouse.position),
                MouseEventKind::Drag(_) => {
                    assert_eq!(self.cursor.unwrap().x, 10);
                    self.cursor = Some(mouse.position);
                    let mut trace = self.signals.trace.lock().unwrap();
                    trace.updated = trace.queued.elapsed();
                }
                MouseEventKind::Up(_) => assert_eq!(self.cursor.take(), Some(mouse.position)),
                _ => unreachable!(),
            },
            Message::Data => self.received += 1,
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        paint(frame, &self.text, self.received, self.cursor);
    }
}

struct Recorder<'a> {
    signals: &'a Signals,
    data: usize,
    input: usize,
    overtaken: usize,
    samples: Vec<Sample>,
    base: HeapCounters,
}

impl FrameObserver for Recorder<'_> {
    fn on_frame(&mut self, _: &FrameMetrics) {
        panic!("missing cause")
    }
    fn on_batch(&mut self, cause: FrameCause, m: &FrameMetrics) {
        match cause {
            FrameCause::Messages(n) => {
                self.data += n as usize;
                if self.data % BURST == 0 {
                    self.signals.drained.notify_one();
                }
            }
            FrameCause::Input(1) => {
                assert!(m.produced);
                let round = self.input / 3;
                if self.input % 3 == 1 && round >= WARMUP {
                    let trace = self.signals.trace.lock().unwrap();
                    self.samples.push(Sample {
                        queue: trace.read,
                        update: trace.updated,
                        total: trace.queued.elapsed(),
                    });
                    self.overtaken += usize::from(self.data > round * BURST);
                }
                self.input += 1;
                if self.input == 3 * WARMUP {
                    self.base = HeapCounters::read();
                }
                self.signals.painted.notify_one();
            }
            _ => panic!("unexpected cause {cause:?}"),
        }
    }
}

pub(super) async fn run() {
    let signals = Signals {
        report: Notify::new(),
        painted: Notify::new(),
        drained: Notify::new(),
        trace: Trace::shared(false),
    };
    let app = Panel {
        text: document(),
        signals: &signals,
        received: 0,
        cursor: None,
    };
    let mut events = Mouse {
        signals: &signals,
        sent: 0,
    };
    let mut meter = Recorder {
        signals: &signals,
        data: 0,
        input: 0,
        overtaken: 0,
        samples: Vec::with_capacity(REPORTS),
        base: HeapCounters::read(),
    };
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(BURST).unwrap());
    let control = async {
        for _ in 0..WARMUP + REPORTS {
            tokio::task::yield_now().await;
            signals.report.notify_one(); // press
            signals.painted.notified().await;
            // Give the UI one empty poll even if a preemption during the
            // press made it exhaust its input budget and yield early.
            tokio::task::yield_now().await;
            // The UI has yielded with neither source ready. Both will
            // be ready at its next poll. Time starts at motion enqueue.
            // Register before publishing every burst, including warmup.
            // Otherwise only a split burst waits on an empty Notify,
            // and the first such wait can allocate a mutex on macOS.
            let mut drained = std::pin::pin!(signals.drained.notified());
            assert!(!drained.as_mut().enable());
            tx.try_send_batch([Message::Data; BURST]).unwrap();
            signals.trace.lock().unwrap().queued = Instant::now();
            signals.report.notify_one(); // drag
            signals.painted.notified().await;
            drained.await;
            signals.report.notify_one(); // release
            signals.painted.notified().await;
        }
        let cost = HeapCounters::read();
        signals.report.notify_one(); // EOF
        cost
    };
    let (done, end) = tokio::join!(biased;
        run_async_with_inbox_and_observer(
            CachedApp::new(app), TestBackend::new(400, 120), &mut events, &mut inbox, &mut meter,
        ),
        control,
    );
    let cost = end.delta(&meter.base);
    assert_eq!(
        done.unwrap().into_inner().received,
        BURST * (WARMUP + REPORTS)
    );
    assert_eq!(meter.data, BURST * (WARMUP + REPORTS));
    assert_eq!(meter.input, 3 * (WARMUP + REPORTS));
    assert!(inbox.is_empty());
    eprintln!(
        "idle pointer: {REPORTS} reports at 400x120, {} overtaken by {BURST}-item bursts, {} calls, {} bytes",
        meter.overtaken, cost.allocs, cost.bytes,
    );
    report(&mut meter.samples);
    assert_eq!(cost, HeapCounters::default());
    assert_eq!(meter.overtaken, 0);
}
