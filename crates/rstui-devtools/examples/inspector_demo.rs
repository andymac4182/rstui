//! A bounded event log beside the details of a pinned request.
//! Run the interactive `inspect` example to record and inspect live frames.

use rstui_core::{Terminal, TestBackend};
use rstui_devtools::{
    Diagnostic, EventLog, Inspector, InspectorPanel, InspectorState, PerfSession,
};
use rstui_widgets::{Block, LogLevel};
use std::time::Duration;

fn main() {
    let mut log = EventLog::with_capacity(100);
    for (i, (target, name, level)) in [
        ("Inbox", "refresh", LogLevel::Info),
        ("Query", "cache hit", LogLevel::Debug),
        ("Sync", "retry", LogLevel::Warn),
        ("Jobs", "completed", LogLevel::Info),
        ("Sync", "checkpoint", LogLevel::Info),
        ("Search", "loaded", LogLevel::Info),
        ("Query", "invalidated", LogLevel::Debug),
        ("Sync", "saved", LogLevel::Info),
    ]
    .into_iter()
    .enumerate()
    {
        let mut event = Diagnostic::new(level, target, name);
        event.correlation = Some(41 + i as u64);
        event.elapsed = Some(Duration::from_millis(10 + 27 * i as u64));
        event.duration = Some(Duration::from_micros(80 + 12 * i as u64));
        log.record(event);
    }
    let frames = PerfSession::with_capacity(300);
    let panels: &[&dyn InspectorPanel] = &[&log, &frames];
    let mut state = InspectorState::default();
    state.select(3);
    let mut terminal = Terminal::new(TestBackend::new(78, 13)).unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Inspector ");
            let body = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(Inspector::new(panels, &state), body);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
