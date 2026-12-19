fn shortcut_preferences_updates() {
    use rstui_core::{Event, KeyCode, KeyEvent, Position, Terminal, TestBackend};
    use rstui_keymap::{Action, Keymap, Keymaps, ShortcutPreferences};
    let mut profile = Keymap::new("Main");
    for i in 0..=u8::MAX {
        profile.bind(Action::Goto(i), &["ctrl+g"]);
    }
    let mut maps = Keymaps::from_maps(vec![profile]);
    let mut panel = ShortcutPreferences::new(&maps).track_releases(6);
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let start = snapshot();
    let area = terminal.area();
    for i in 0..24 {
        panel.set_filter(if i % 2 == 0 { "app.goto" } else { "2" });
        panel.handle(KeyCode::PageDown.into(), &mut maps, area);
        let row = panel.hit_test(area, Position::new(44, 3)).unwrap();
        panel.select(row);
        panel.record(true);
        let key = KeyEvent::from_code(KeyCode::F(i + 1));
        panel.handle_event(&Event::Key(key), 3, &mut maps, area);
        terminal
            .draw(|frame| frame.render_widget(&panel, area))
            .unwrap();
        panel.handle_event(&Event::FocusLost, 5, &mut maps, area);
        panel.handle(KeyCode::Esc.into(), &mut maps, area);
    }
    check_allocations(
        start,
        "filter shortcuts, change pages, record alternatives and reset held keys",
    );
}
