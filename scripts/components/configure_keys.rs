fn configure_keys_updates() {
    use rstui_core::{Terminal, TestBackend};
    use rstui_keymap::{Action, Keymap, Keymaps, ShortcutPreferences};
    let names: Vec<_> = (0..10_000)
        .map(|i| format!("g {} {} {} {}", i / 1000, i / 100 % 10, i / 10 % 10, i % 10))
        .collect();
    let mut map = Keymap::with_capacity("Commands", names.len());
    let start = snapshot();
    for (i, keys) in names.iter().enumerate() {
        map.bind(Action::Goto((i % 256) as u8), &[keys]);
    }
    check_allocations(
        start,
        "register 10,000 single shortcuts in a reserved profile",
    );

    let mut maps = Keymaps::new();
    let mut stock = ShortcutPreferences::new(&maps);
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let large = Keymaps::from_maps(vec![map]);
    let mut prefs = ShortcutPreferences::new(&large);
    let mut paint = |prefs: &ShortcutPreferences| {
        terminal
            .draw(|frame| frame.render_widget(prefs, frame.area()))
            .unwrap();
    };
    paint(&prefs);
    paint(&stock);
    let start = snapshot();
    for _ in 0..10 {
        assert!(large.conflicts().is_empty());
        prefs.refresh(&large);
        assert_eq!(prefs.len(), 256);
        paint(&prefs);
        for _ in 0..3 {
            maps.cycle();
            stock.refresh(&maps);
            paint(&stock);
        }
    }
    check_allocations(
        start,
        "refresh grouped shortcuts, audit unique bindings and cycle stock profiles at 400x120",
    );
}
