fn key_dispatch_updates() {
    use rstui_core::{KeyCode, KeyEvent};
    use rstui_keymap::{Action, Capture, Dispatch, Keymap, Keymaps};
    let mut map = Keymap::new("Large");
    for i in 0..10_000 {
        let seq = format!("g {} {} {} {}", i / 1000, i / 100 % 10, i / 10 % 10, i % 10);
        map.bind(Action::Goto((i % 256) as u8), &[&seq]);
    }
    map.bind_in("editor", Action::Custom("save"), &["g 1"]);
    let mut maps = Keymaps::from_maps(vec![map]);
    maps.register_context("editor", Capture::Text);
    let key = |c| KeyEvent::from_code(KeyCode::Char(c));
    let digit = |i: usize| key(char::from(b'0' + (i % 10) as u8));
    let g = key('g');
    let start = snapshot();
    maps.set_context("shell");
    for name in ["pane", "editor", "modal"] {
        maps.push_context(name);
    }
    for name in ["modal", "editor", "pane"] {
        assert_eq!(maps.pop_context(), Some(name));
    }
    for i in 0..10_000 {
        let now = i as u64;
        for event in [g, digit(i / 1000), digit(i / 100), digit(i / 10)] {
            assert_eq!(maps.dispatch(&event, now), Dispatch::Pending);
        }
        assert_eq!(
            maps.dispatch(&digit(i), now),
            Dispatch::Act(Action::Goto((i % 256) as u8))
        );
        assert_eq!(maps.dispatch(&g, now), Dispatch::Pending);
        assert_eq!(maps.dispatch(&key('z'), now), Dispatch::Fall);
        maps.push_context("editor");
        assert_eq!(maps.dispatch(&g, now), Dispatch::Pending);
        assert_eq!(
            maps.dispatch(&digit(1), now),
            Dispatch::Act(Action::Custom("save"))
        );
        assert_eq!(maps.dispatch(&key('z'), now), Dispatch::Fall);
        maps.pop_context();
    }
    check_allocations(
        start,
        "100,000 indexed dispatches with focus changes, mismatches and text capture",
    );
}
