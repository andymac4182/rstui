//! [`DevTools`] — a Chrome-DevTools-style overlay (ADR 0018 §5).
//!
//! A **pure projection** of a caller-owned [`PerfMeter`] (ADR 0012): it
//! reads the recorded [`PerfSession`], owns nothing,
//! mutates only the [`Buffer`], and is built entirely from existing
//! `rstui-widgets` primitives — it adds no rendering machinery. The
//! selected tab and whether it is shown at all are ordinary caller-owned
//! state (`tab: usize`, a `show` bool) the app toggles in `update`, never
//! widget-driven.
//!
//! Four tabs, mirroring a browser's: **Performance** (per-phase frame
//! cost + FPS + history), **Memory** (live/peak/per-frame allocation +
//! leak hint), **Events** (input→update and input→frame latency + the RT-01
//! signal), **Inspect** (session summary + RT-01 skip ratio).

use rstui_core::{Buffer, Constraint, Layout, Line, Rect, Style, Widget};
use rstui_widgets::{Block, Paragraph, StatPanel, Tabs, Wrap};

use crate::observer::PerfMeter;
use crate::session::{PerfSession, Phase};
use std::time::Duration;

/// The overlay tab labels, in order; index with [`DevTools::tab`].
pub const TABS: [&str; 4] = ["Performance", "Memory", "Events", "Inspect"];

/// A Chrome-DevTools-style overlay projecting a borrowed [`PerfMeter`].
///
/// Construct in `view`, select the tab from caller-owned state, optionally
/// frame it, and render it over your UI (typically gated behind a
/// caller-owned "show devtools" flag toggled by a hotkey).
#[derive(Debug)]
pub struct DevTools<'a> {
    meter: &'a PerfMeter,
    tab: usize,
    block: Option<Block<'a>>,
    style: Style,
}

impl<'a> DevTools<'a> {
    /// An overlay projecting `meter`, Performance tab, unframed.
    #[must_use]
    pub fn new(meter: &'a PerfMeter) -> Self {
        Self {
            meter,
            tab: 0,
            block: None,
            style: Style::new(),
        }
    }

    /// Selects the visible tab by index (clamped into [`TABS`]). The index
    /// is caller-owned state — the overlay never changes it itself.
    #[must_use]
    pub fn tab(mut self, tab: usize) -> Self {
        self.tab = tab;
        self
    }

    /// Frames the overlay in `block`; content renders into
    /// [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`] (also fills the content area).
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }
}

/// Adaptive `ns`/`µs`/`ms` formatting (the bench-harness convention).
pub(crate) fn dur(d: Duration) -> rstui_core::InlineText {
    let ns = d.as_nanos();
    if ns < 1_000 {
        rstui_core::format_inline!("{ns} ns")
    } else if ns < 1_000_000 {
        rstui_core::format_inline!("{:.2} µs", ns as f64 / 1_000.0)
    } else {
        rstui_core::format_inline!("{:.2} ms", ns as f64 / 1_000_000.0)
    }
}

/// Adaptive `B`/`KiB`/`MiB` formatting.
fn bytes(n: impl Into<u128>) -> rstui_core::InlineText {
    let n = n.into();
    if n < 1024 {
        rstui_core::format_inline!("{n} B")
    } else if n < 1024 * 1024 {
        rstui_core::format_inline!("{:.1} KiB", n as f64 / 1024.0)
    } else {
        rstui_core::format_inline!("{:.1} MiB", n as f64 / (1024.0 * 1024.0))
    }
}

/// One labelled card: a bordered [`StatPanel`] with a caption, a big
/// value, and an optional inline sparkline.
fn card(area: Rect, buf: &mut Buffer, caption: &str, value: &str, spark: &[u64]) {
    if area.is_empty() {
        return;
    }
    let panel = StatPanel::plain(value, caption).sparkline(spark);
    // Keep both caption and value visible before spending rows on borders.
    if area.height >= 4 {
        panel.block(Block::bordered()).render(area, buf);
    } else {
        panel.render(area, buf);
    }
}

// Show the most recent samples that fit the card. The old path copied
// every sample, then clipped the graph to the oldest few frames.
fn spark(
    storage: &mut [u64],
    width: u16,
    samples: impl DoubleEndedIterator<Item = u64> + ExactSizeIterator,
) -> &[u64] {
    let n = storage
        .len()
        .min(usize::from(width.saturating_sub(2)))
        .min(samples.len());
    let slots = &mut storage[..n];
    for (slot, sample) in slots.iter_mut().rev().zip(samples.rev()) {
        *slot = sample;
    }
    slots
}

fn note(label: &str, area: Rect, buf: &mut Buffer) {
    let block = Block::bordered();
    let inner = block.inner(area);
    block.render(area, buf);
    Paragraph::render_wrapped(label, Wrap { trim: true }, Style::new(), inner, buf);
}

/// Splits the body into a 2×2 grid above the history strip.
fn grid(body: Rect) -> ([Rect; 4], Rect) {
    let note_rows = body.height.saturating_sub(8).min(7);
    let [cards, hist] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(note_rows)]).areas(body);
    let [top, bot] = Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(cards);
    let [a, b] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(top);
    let [c, d] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(bot);
    ([a, b, c, d], hist)
}

impl DevTools<'_> {
    fn performance(&self, s: &PerfSession, body: Rect, buf: &mut Buffer) {
        let total = s.phase(Phase::Total);
        let view = s.phase(Phase::View);
        let flush = s.phase(Phase::Flush);
        let logic = s.phase(Phase::Update);
        let (cells, hist) = grid(body);
        let mut storage = [0; 512];
        let totals = spark(
            &mut storage,
            cells[0].width,
            s.samples().map(|f| f.total.as_micros() as u64),
        );
        card(
            cells[0],
            buf,
            "Active FPS (window)",
            &rstui_core::format_inline!("{:.0}", s.fps()),
            totals,
        );
        card(
            cells[1],
            buf,
            "frame p50 / p99",
            &rstui_core::format_inline!("{} / {}", dur(total.median), dur(total.p99)),
            totals,
        );
        card(
            cells[2],
            buf,
            "logic p50 (Scripting)",
            &dur(logic.median),
            &[],
        );
        card(
            cells[3],
            buf,
            "view / flush p50",
            &rstui_core::format_inline!("{} / {}", dur(view.median), dur(flush.median)),
            &[],
        );
        let label = rstui_core::InlineText::<256>::new(format_args!(
            "frame total — min {}  p50 {}  p95 {}  p99 {}  max {}   ({} frames)",
            dur(total.min),
            dur(total.median),
            dur(total.p95),
            dur(total.p99),
            dur(total.max),
            s.len(),
        ));
        note(&label, hist, buf);
    }

    fn memory(&self, s: &PerfSession, body: Rect, buf: &mut Buffer) {
        let snap = crate::alloc::snapshot();
        let totals = s.totals();
        let net = totals.net;
        let allocs = totals.allocs;
        let frees = totals.deallocs;
        let window_bytes = totals.bytes;
        let (cells, hist) = grid(body);
        let mut storage = [0; 512];
        let per_frame = spark(
            &mut storage,
            cells[0].width,
            s.samples().map(|f| f.alloc.bytes),
        );
        card(
            cells[0],
            buf,
            "live heap",
            &bytes(snap.live_bytes as u64),
            per_frame,
        );
        card(
            cells[1],
            buf,
            "peak heap",
            &bytes(snap.peak_bytes as u64),
            &[],
        );
        card(
            cells[2],
            buf,
            "alloc bytes (window)",
            &bytes(window_bytes),
            per_frame,
        );
        card(
            cells[3],
            buf,
            "allocs vs frees (window)",
            &rstui_core::format_inline!("{allocs} / {frees}"),
            &[],
        );
        // A persistently positive net-live with allocs > frees across the
        // window is the per-frame-leak signature (ADR 0018 §2).
        let leak = net > 0 && allocs > frees && !s.is_empty();
        fn details(args: std::fmt::Arguments<'_>) -> rstui_core::InlineText<256> {
            rstui_core::InlineText::new(args)
        }
        let verdict = if s.is_empty() {
            details(format_args!("no frames recorded"))
        } else if leak {
            details(format_args!(
                "LEAK SUSPECT — live heap grew by {} over {} frames ({allocs} allocs, {frees} frees). Check whether growth continues.",
                bytes(net.unsigned_abs()),
                s.len(),
            ))
        } else {
            details(format_args!(
                "Live heap changed by {}{} over {} frames.",
                if net >= 0 { "+" } else { "-" },
                bytes(net.unsigned_abs()),
                s.len(),
            ))
        };
        note(&verdict, hist, buf);
    }

    // Make room for individual reports only on a tall enough viewport.
    // The compact view keeps the four existing batch cards and totals.
    fn input_rows(&self, body: Rect, buf: &mut Buffer) -> Rect {
        use rstui_core::{Position, Size};
        use rstui_runtime::InputKind;
        if body.width < 76 || body.height < 19 {
            return body;
        }
        let rows = [
            ("Press", InputKind::Press),
            ("Drag", InputKind::Drag),
            ("Release", InputKind::Release),
            ("Scroll", InputKind::Scroll),
            ("Key", InputKind::Key),
            ("Move", InputKind::Move),
            ("Paste", InputKind::Paste),
            ("Resize", InputKind::Resize(Size::default())),
            ("Focus", InputKind::Focus),
            ("Other", InputKind::Unknown),
        ]
        .map(|(label, kind)| (label, self.meter.input_stats(kind)));
        let count = rows.iter().filter(|(_, v)| v.is_some()).count() as u16;
        if count == 0 {
            return body;
        }
        let [rest, area] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length((count + 3).min(body.height - 13)),
        ])
        .areas(body);
        let block = Block::bordered().title_str(" Individual reports · times from dispatch ");
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.is_empty() {
            return rest;
        }
        buf.set_fmt(
            Position::new(inner.x, inner.y),
            inner.width,
            format_args!(
                "{:<9}{:>9}{:>14}{:>14}{:>12}{:>14}",
                "Input", "Reports", "Handler p50", "Handler p99", "With frame", "Flush p99"
            ),
            Style::new(),
        );
        let present = rows
            .into_iter()
            .filter_map(|(label, stats)| Some((label, stats?)));
        for (y, (label, stats)) in (inner.y + 1..inner.bottom()).zip(present) {
            let flush = stats
                .to_flush
                .map_or_else(|| rstui_core::format_inline!("—"), |times| dur(times.p99));
            buf.set_fmt(
                Position::new(inner.x, y),
                inner.width,
                format_args!(
                    "{label:<9}{:>9}{:>14}{:>14}{:>12}{:>14}",
                    stats.reports,
                    dur(stats.handler.median).as_str(),
                    dur(stats.handler.p99).as_str(),
                    stats.with_frame,
                    flush.as_str()
                ),
                Style::new(),
            );
        }
        rest
    }

    fn events(&self, s: &PerfSession, body: Rect, buf: &mut Buffer) {
        let body = self.input_rows(body, buf);
        let update = s.phase(Phase::InputUpdate);
        let paint = s.phase(Phase::InputLatency);
        let totals = s.totals();
        let (cells, hist) = grid(body);
        let display = |value| {
            if totals.input_frames == 0 {
                rstui_core::format_inline!("—")
            } else {
                dur(value)
            }
        };
        // Only walk the most recent samples that fit in the cards.
        // Empty slots in the traces are non-input or skipped frames.
        let mut storage = [0; 512];
        let trace = |value: Option<Duration>| {
            value.map_or(0, |d| d.as_nanos().min(u128::from(u64::MAX)) as u64)
        };
        let updates = spark(
            &mut storage,
            cells[0].width,
            s.samples().map(|f| trace(f.input_to_update())),
        );
        card(
            cells[0],
            buf,
            "input→update p50",
            &display(update.median),
            updates,
        );
        card(cells[1], buf, "input→update p99", &display(update.p99), &[]);
        let frames = spark(
            &mut storage,
            cells[2].width,
            s.samples().map(|f| trace(f.input_to_frame())),
        );
        card(
            cells[2],
            buf,
            "input→frame p50",
            &display(paint.median),
            frames,
        );
        card(cells[3], buf, "input→frame p99", &display(paint.p99), &[]);
        let skipped = s.len().saturating_sub(totals.produced);
        use std::fmt::Write;
        let mut msg = rstui_core::InlineText::<320>::from("");
        if totals.handler_frames > 0 {
            let handlers = s.phase(Phase::InputHandler);
            let _ = write!(
                msg,
                "Input→handler p50 {} / p99 {}. ",
                dur(handlers.median),
                dur(handlers.p99)
            );
        }
        let _ = write!(
            msg,
            "{} events, {} input frames, up to {} events per batch. Worst input→frame {}. RT-01 skipped {skipped} repaints.",
            totals.input,
            totals.input_frames,
            s.max_input(),
            display(paint.max)
        );
        note(&msg, hist, buf);
    }

    fn inspect(&self, s: &PerfSession, body: Rect, buf: &mut Buffer) {
        let produced = s.totals().produced;
        let update = s.phase(Phase::Update);
        let view = s.phase(Phase::View);
        let flush = s.phase(Phase::Flush);
        let total = s.phase(Phase::Total);
        let lines = [
            rstui_core::format_inline!("frames recorded (window) : {}", s.len()),
            rstui_core::format_inline!("frames total (all-time)  : {}", s.total_frames()),
            rstui_core::format_inline!(
                "repainted / skipped      : {} / {}",
                produced,
                s.len() - produced
            ),
            rstui_core::format_inline!("fps (window)             : {:.1}", s.fps()),
            rstui_core::format_inline!(
                "input {}  replies {}  messages {}  ticks {}",
                s.totals().input,
                s.totals().replies,
                s.totals().messages,
                s.totals().ticks
            ),
            rstui_core::format_inline!(
                "logic  p50 / p99         : {} / {}",
                dur(update.median),
                dur(update.p99)
            ),
            rstui_core::format_inline!(
                "view   p50 / p99         : {} / {}",
                dur(view.median),
                dur(view.p99)
            ),
            rstui_core::format_inline!(
                "flush  p50 / p99         : {} / {}",
                dur(flush.median),
                dur(flush.p99)
            ),
            rstui_core::format_inline!(
                "frame  p50 / p99 / max   : {} / {} / {}",
                dur(total.median),
                dur(total.p99),
                dur(total.max)
            ),
        ];
        let block = Block::bordered().title_str(" session ");
        let inner = block.inner(body);
        block.render(body, buf);
        for (y, line) in (inner.top()..inner.bottom()).zip(lines.iter()) {
            Line::render_spans(
                &[rstui_core::Span::raw(line.as_str())],
                Rect::new(inner.x, y, inner.width, 1),
                buf,
                Style::new(),
            );
        }
    }
}

impl Widget for DevTools<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        // This is an opaque overlay. A style alone preserves the
        // background's glyphs, including in the block's padding.
        buf.clear_region(area);
        let inner = match &self.block {
            Some(b) => b.inner(area),
            None => area,
        };
        if let Some(b) = &self.block {
            b.render_ref(area, buf);
        }
        if inner.is_empty() {
            return;
        }
        buf.set_style(inner, self.style);

        let [tab_strip, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
        let tab = self.tab.min(TABS.len() - 1);
        Tabs::from_labels(&TABS)
            .selected(Some(tab))
            .render(tab_strip, buf);

        self.meter.with_session(|s| match tab {
            0 => self.performance(s, body, buf),
            1 => self.memory(s, body, buf),
            2 => self.events(s, body, buf),
            _ => self.inspect(s, body, buf),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observer::DevToolsAdapter;
    use rstui_core::Position;
    use rstui_runtime::{FrameMetrics, FrameObserver};

    fn feed(meter: &PerfMeter, n: u64) {
        let mut dt = DevToolsAdapter::new(meter);
        for i in 0..n {
            dt.on_frame(&FrameMetrics {
                frame: i,
                logic: Duration::from_micros(40),
                view: Duration::from_micros(30),
                flush: Duration::from_micros(12),
                total: Duration::from_micros(82),
                produced: i % 5 != 0, // some RT-01 skips
                events_coalesced: if i % 5 == 0 { 64 } else { 1 },
                input_latency: Duration::from_micros(82),
            });
        }
    }

    fn render_tab(meter: &PerfMeter, tab: usize) -> String {
        let area = Rect::new(0, 0, 64, 16);
        let mut b = Buffer::empty(area);
        DevTools::new(meter)
            .tab(tab)
            .block(Block::bordered())
            .render(area, &mut b);
        let mut out = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                out.push(b.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn the_overlay_replaces_underlying_glyphs_and_styles_only_inside_its_area() {
        use rstui_core::{Cell, Color};
        let meter = PerfMeter::with_capacity(16).with_input_history(8);
        feed(&meter, 5);
        let outer = Rect::new(3, 2, 126, 31);
        let area = Rect::new(6, 5, 114, 26);
        let behind = Cell {
            fg: Color::Red,
            ..Cell::new('▓')
        };
        for tab in 0..TABS.len() {
            for block in [false, true] {
                let paint = |buf: &mut Buffer| {
                    let panel = DevTools::new(&meter)
                        .tab(tab)
                        .style(Style::new().bg(Color::Blue));
                    if block {
                        panel.block(Block::bordered()).render(area, buf);
                    } else {
                        panel.render(area, buf);
                    }
                };
                let mut blank = Buffer::empty(outer);
                let mut layered = Buffer::filled(outer, behind);
                paint(&mut blank);
                paint(&mut layered);
                for y in outer.y..outer.bottom() {
                    for x in outer.x..outer.right() {
                        let p = Position::new(x, y);
                        let expected = if area.contains(p) {
                            blank.get(p)
                        } else {
                            Some(&behind)
                        };
                        assert_eq!(layered.get(p), expected, "tab {tab}, block {block}, {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_tab_renders_a_non_empty_panel_and_is_total() {
        let meter = PerfMeter::with_capacity(120);
        feed(&meter, 60);
        for tab in 0..TABS.len() {
            let s = render_tab(&meter, tab);
            assert!(s.contains('│'), "tab {tab}: expected a bordered panel");
            // The tab strip shows all four labels.
            assert!(
                s.contains("Performance") && s.contains("Inspect"),
                "tab {tab}: tab strip"
            );
        }
        // Performance shows the FPS and a frame stat; Events explains RT-01.
        let perf = render_tab(&meter, 0);
        assert!(perf.contains("FPS") || perf.contains("frame"));
        let events = render_tab(&meter, 2);
        assert!(events.contains("RT-01"));
        assert!(events.contains("input→update p50"));
        assert!(events.contains("input→frame p99"));
        assert!(!events.contains("Input→handler"));
        assert!(events.contains("40.00 µs"));
        assert!(events.contains("82.00 µs"));
        let inspect = render_tab(&meter, 3);
        assert!(inspect.contains("frames recorded"));
    }

    #[test]
    fn events_show_the_drop_even_after_many_more_moves() {
        use rstui_runtime::InputKind;
        let meter = PerfMeter::with_capacity(10).with_input_history(3);
        let mut dt = DevToolsAdapter::new(&meter);
        for i in 0..10 {
            let now = std::time::Instant::now();
            let (kind, elapsed) = if i == 0 {
                (InputKind::Release, Duration::from_micros(12))
            } else {
                (InputKind::Drag, Duration::from_nanos(75))
            };
            dt.on_input_start(1, now);
            dt.on_input_kind(1, kind, elapsed);
            dt.on_input_batch(
                now,
                elapsed,
                &FrameMetrics {
                    frame: i,
                    logic: elapsed,
                    view: Duration::ZERO,
                    flush: Duration::ZERO,
                    total: elapsed,
                    produced: i != 0,
                    events_coalesced: 1,
                    input_latency: elapsed,
                },
            );
        }
        let area = Rect::new(1, 2, 78, 22);
        let mut b = Buffer::empty(area);
        DevTools::new(&meter).tab(2).render(area, &mut b);
        let row = |name: &str| {
            b.cells()
                .chunks(78)
                .map(|cells| cells.iter().map(|c| c.symbol).collect::<String>())
                .find(|line| line.contains(name))
                .unwrap()
        };
        let drag = row("Drag");
        assert!(drag.contains("75 ns") && drag.contains(" 3 "), "{drag}");
        let release = row("Release");
        assert!(
            release.contains("12.00 µs") && release.contains('—'),
            "{release}"
        );
        assert!(!render_tab(&meter, 2).contains("Individual reports"));
    }

    #[test]
    fn events_show_handler_and_ready_times_separately() {
        let meter = PerfMeter::with_capacity(4);
        let mut dt = DevToolsAdapter::new(&meter);
        for (i, micros) in [11, 24, 36].into_iter().enumerate() {
            dt.on_input_batch(
                std::time::Instant::now(),
                Duration::from_micros(micros),
                &FrameMetrics {
                    frame: i as u64,
                    logic: Duration::from_micros(40),
                    view: Duration::from_micros(30),
                    flush: Duration::from_micros(12),
                    total: Duration::from_micros(82),
                    produced: true,
                    events_coalesced: 2,
                    input_latency: Duration::from_micros(82),
                },
            );
        }
        let events = render_tab(&meter, 2);
        assert!(
            events.contains("Input→handler p50 24.00 µs / p99 36.00 µs"),
            "{events}"
        );
        assert!(events.contains("40.00 µs"));
    }

    #[test]
    fn empty_session_and_zero_area_are_no_ops_not_panics() {
        let meter = PerfMeter::with_capacity(8);
        // Empty session: still renders the chrome, no panic, no divide-by-zero.
        let s = render_tab(&meter, 1);
        assert!(s.contains("no frames recorded") || s.contains('│'));
        // Zero area: total no-op.
        let mut b = Buffer::empty(Rect::new(0, 0, 1, 1));
        DevTools::new(&meter).render(Rect::new(0, 0, 0, 0), &mut b);
        // An out-of-range tab clamps rather than panicking.
        let mut b2 = Buffer::empty(Rect::new(0, 0, 20, 6));
        DevTools::new(&meter)
            .tab(99)
            .render(Rect::new(0, 0, 20, 6), &mut b2);
    }
}
