fn inspector_actions_updates() {
    use rstui_core::{Event, KeyCode, KeyEvent, Position, Rect, Terminal, TestBackend};
    use rstui_devtools::{Diagnostic, EventLog, Inspector, InspectorPanel, InspectorState};
    use rstui_widgets::LogLevel;

    let mut log = EventLog::with_capacity(100_000);
    let help = Diagnostic::new(LogLevel::Info, "jobs", "loaded");
    let warn = Diagnostic::new(LogLevel::Warn, "sync", "retry").here();
    for i in 0..100_000 {
        log.record(if i % 2 == 0 { help } else { warn });
    }
    let mut state = InspectorState::default();
    let area = Rect::new(0, 0, 400, 120);
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let keys = [
        KeyCode::PageUp,
        KeyCode::Up,
        KeyCode::End,
        KeyCode::Home,
        KeyCode::PageDown,
        KeyCode::Char('s'),
        KeyCode::Char('d'),
        KeyCode::Down,
    ];
    let start = snapshot();
    for i in 0..1_000 {
        if i % 100 == 0 {
            if i % 200 == 0 {
                log.set_filter(LogLevel::Warn, "ret");
            } else {
                log.set_filter(LogLevel::Trace, "");
            }
        }
        for _ in 0..50 {
            log.record(help);
            log.record(warn);
        }
        let panels: &[&dyn InspectorPanel] = &[&log];
        state.handle(
            panels,
            area,
            &Event::Key(KeyEvent::from_code(keys[i % keys.len()])),
        );
        let view = Inspector::new(panels, &state);
        std::hint::black_box(view.hit_test(area, Position::new(1, 20)));
        terminal.draw(|f| f.render_widget(view, area)).unwrap();
    }
    assert_eq!(log.retained(), 100_000);
    check_allocations(
        start,
        "Inspector: 100k ring updates, filtering, navigation and redraw",
    );
}
