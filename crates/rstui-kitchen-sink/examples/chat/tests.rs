use super::*;
use rstui_core::KeyEvent;

#[test]
fn incremental_frames_match_complete_redraws() {
    use rstui_core::{Terminal, TestBackend};
    let mut app = Chat::new(100);
    let mut fast = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut oracle = Terminal::new(TestBackend::new(400, 120)).unwrap();
    for step in 0..125 {
        app.ingest(50);
        match step {
            9 | 18 | 22 | 85 => {
                let _ = app.key(KeyCode::Char('p'));
            }
            10 => app.open(99),
            24 => app.open(5),
            13 => app.open(0),
            14 => {
                let _ = app.key(KeyCode::PageUp);
            }
            15 => {
                let _ = app.key(KeyCode::Char('/'));
                app.type_text("9999");
            }
            16 => {
                let _ = app.key(KeyCode::Esc);
            }
            30 | 60 | 90 => {
                let (w, h) = match step {
                    30 => (60, 24),
                    60 => (284, 92),
                    _ => (400, 120),
                };
                fast.backend_mut().resize(w, h);
                oracle.backend_mut().resize(w, h);
            }
            _ => {}
        }
        fast.draw(|f| app.view(f)).unwrap();
        app.pane.set(None);
        oracle.draw(|f| app.view(f)).unwrap();
        let fast_cells = fast.backend().buffer().cells();
        let full_cells = oracle.backend().buffer().cells();
        assert_eq!(fast_cells.len(), full_cells.len());
        if let Some(i) = fast_cells.iter().zip(full_cells).position(|(a, b)| a != b) {
            assert_eq!(fast_cells[i], full_cells[i], "step {step}, cell {i}");
        }
    }
}

#[test]
fn a_pinned_room_tracks_live_messages_and_hides_on_narrow_screens() {
    let mut h = Harness::new(Chat::new(10), 250, 89);
    key(&mut h, KeyCode::Char('p'));
    assert!(h.snapshot().contains("Pinned · open"));
    key(&mut h, KeyCode::Down);
    assert!(h.snapshot().contains("PINNED  # general"));
    h.message(Msg::Batch(50));
    assert!(h.snapshot().contains("# announcements"));
    h.resize(120, 45);
    assert!(!h.snapshot().contains("PINNED"));
    h.resize(180, 45);
    assert!(h.snapshot().contains("PINNED  # general"));
    key(&mut h, KeyCode::Char('p'));
    assert!(!h.snapshot().contains("PINNED"));
}

fn key(h: &mut Harness<Chat>, code: KeyCode) {
    h.handle(Event::from(KeyEvent::from_code(code)));
}

#[test]
fn full_rings_evict_oldest_and_count_unread() {
    let mut chat = Chat::new(11);
    chat.ingest(50_000);
    assert_eq!(chat.received, 50_000);
    assert_eq!(chat.channels.iter().map(|c| c.unread).sum::<u32>(), 49_990);
    for id in 0..chat.history.channels() {
        let posts = chat.history.channel(id);
        assert_eq!(posts.len(), HISTORY);
        assert!(posts.front().unwrap().id < posts.back().unwrap().id);
    }
    chat.open(10);
    assert_eq!(chat.channels[10].unread, 0);
}

#[test]
fn search_preview_reply_scroll_and_resize() {
    let mut h = Harness::new(Chat::new(50), 98, 22);
    h.message(Msg::Batch(100));
    key(&mut h, KeyCode::Char('/'));
    h.handle(Event::Paste("#TEAM-0049".into()));
    assert_eq!(h.app().matches, vec![49]);
    assert_eq!(h.app().active, 0);
    key(&mut h, KeyCode::Enter);
    assert_eq!(h.app().active, 49);
    key(&mut h, KeyCode::Enter);
    h.handle(Event::Paste("hello\nworld".into()));
    key(&mut h, KeyCode::Enter);
    assert!(h.snapshot().contains("helloworld"));
    key(&mut h, KeyCode::PageUp);
    let before = h.app().scroll;
    h.message(Msg::Batch(100));
    assert!(h.app().scroll > before);
    key(&mut h, KeyCode::End);
    assert_eq!(h.app().scroll, 0);
    for (w, hgt) in [(0, 0), (13, 3), (42, 9), (71, 12), (72, 20), (130, 90)] {
        h.resize(w, hgt);
    }
    key(&mut h, KeyCode::Char('q'));
    assert!(!h.is_running());
}

#[test]
fn message_limits_keep_utf8_and_reject_controls() {
    let mut chat = Chat::new(3);
    let _ = chat.key(KeyCode::Enter);
    chat.type_text(&format!("\u{1b}{}é", "a".repeat(BODY_BYTES - 1)));
    assert_eq!(chat.draft.len(), BODY_BYTES - 1);
    let post = Post::new(1, 0, &"猫".repeat(BODY_BYTES));
    assert_eq!(post.text(), "猫".repeat(BODY_BYTES / 3));
}

#[test]
fn pacing_carries_fractional_messages_and_bounds_each_batch() {
    let mut chat = Chat::new(20);
    let start = Instant::now();
    chat.advance(start);
    for i in 1..=100 {
        chat.advance(start + Duration::from_micros(11 * i));
    }
    assert_eq!(chat.received, 55);
    chat.advance(start + Duration::from_secs(1));
    assert_eq!(chat.received, 55 + MAX_TICK);
    for _ in 0..RATE.div_ceil(MAX_TICK) {
        chat.advance(start + Duration::from_secs(1));
    }
    assert_eq!(chat.received, RATE);
    let _ = chat.key(KeyCode::Char(' '));
    assert_eq!(chat.tick_rate(), None);
    let _ = chat.key(KeyCode::Char(' '));
    chat.advance(start + Duration::from_secs(10));
    assert_eq!(chat.received, RATE);
}

#[test]
fn scrolling_both_sides_matches_repainting_every_message() {
    use rstui_core::{Terminal, TestBackend};
    let mut app = Chat::new(8);
    app.pinned = Some(0);
    app.open(2);
    for (w, h) in [(400, 120), (179, 24), (180, 9), (181, 45), (250, 89)] {
        app.pane.set(None);
        let mut fast = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut full = Terminal::new(TestBackend::new(w, h)).unwrap();
        for i in 0..52 {
            if i == 21 {
                let _ = app.key(KeyCode::PageUp);
            }
            if i == 25 {
                let _ = app.key(KeyCode::End);
            }
            if i == 26 {
                fast.clear().unwrap();
                full.clear().unwrap();
            }
            if i == 31 {
                app.open(0);
            }
            if i == 33 {
                app.open(3);
            }
            if i == 39 {
                app.open(2);
            }
            let count = [1, 1, 2, 5, 0, 32, 1, 70, 1, 0][i % 10];
            for j in 0..count {
                let channel = if i % 4 == 0 { 0 } else { app.active };
                app.receive(channel, j % USERS.len(), POSTS[(i + j) % POSTS.len()]);
            }
            fast.draw(|f| app.view(f)).unwrap();
            app.pane.set(None);
            full.draw(|f| app.view(f)).unwrap();
            let got = fast.backend().buffer().cells();
            let expected = full.backend().buffer().cells();
            if let Some(cell) = got.iter().zip(expected).position(|(a, b)| a != b) {
                assert_eq!(got[cell], expected[cell], "{w}×{h}, step {i}, cell {cell}");
            }
        }
    }
}

#[test]
fn full_height_mac_view_shows_113_posts_in_both_panes() {
    let mut chat = Chat::new(3);
    chat.pinned = Some(0);
    chat.open(2);
    chat.ingest(3 * HISTORY);
    let mut h = Harness::new(chat, 400, 120);
    for _ in 0..3 {
        let screen = h.snapshot();
        let rows = screen.lines().skip(4).take(113).collect::<Vec<_>>();
        assert_eq!(rows.len(), 113);
        for row in rows {
            for x in [26, 214] {
                let id = row.chars().skip(x).take(8).collect::<String>();
                assert!(
                    id.trim().parse::<u64>().is_ok(),
                    "expected a post at {x} on {row}"
                );
            }
        }
        h.message(Msg::Batch(50));
    }
    assert!(std::mem::size_of::<Post>() <= 120);
}

fn mouse(kind: MouseEventKind, x: u16, y: u16) -> Event {
    Event::Mouse(MouseEvent::new(kind, (x, y).into(), KeyModifiers::NONE))
}

#[test]
fn click_and_drag_capture_the_visible_room_without_opening_a_pinned_channel() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    let mut h = Harness::new(Chat::new(CHANNELS), 400, 120);
    h.handle(mouse(Down(Left), 5, 5));
    h.handle(mouse(Up(Left), 6, 5));
    assert_eq!(h.app().active, 1);
    key(&mut h, KeyCode::Char('/'));
    h.handle(Event::Paste("999".into()));
    let room = h.app().matches[1];
    let history = h.app().history.per_channel();
    h.handle(mouse(Down(Left), 1, 5));
    h.message(Msg::Batch(4096));
    h.handle(mouse(Drag(Left), 90, 17));
    let marker = &h.app().channels[room].name;
    assert!(h.snapshot().contains(&format!("Drag # {marker}")));
    h.handle(mouse(Drag(Left), 399, 117));
    assert!(h.snapshot().contains("PIN # "));
    let unread = h.app().channels[room].unread;
    h.handle(mouse(Up(Left), 212, 100));
    assert!(h.app().drag.is_none());
    assert!(h.app().mode == Mode::Browse);
    assert_eq!(h.app().active, 1);
    assert_eq!(h.app().pinned, Some(room));
    assert_eq!(h.app().channels[room].unread, unread);
    assert_eq!(h.app().history.per_channel(), history);
    assert!(!h.snapshot().contains("PIN # "));
    assert!(
        h.snapshot()
            .contains(&format!("PINNED  # {}", h.app().channels[room].name))
    );
    // No motion report required, including while replacing a pin.
    h.handle(mouse(Down(Left), 5, 4));
    h.handle(mouse(Up(Left), 212, 1));
    assert_eq!(h.app().pinned, Some(0));
    key(&mut h, KeyCode::Char('p'));
    assert!(h.app().pinned.is_none());
}

#[test]
fn pointer_hits_follow_the_scrolled_rail_and_respect_input_mode() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Up};
    let mut app = Chat::new(100);
    app.open(99);
    let mut h = Harness::new(app, 200, 15);
    h.handle(mouse(Down(Left), 3, 4));
    h.handle(mouse(Up(Left), 3, 4));
    assert_eq!(h.app().active, 90);
    key(&mut h, KeyCode::Char('i'));
    h.handle(Event::Paste("keep draft".into()));
    h.handle(mouse(Down(Left), 3, 7));
    h.handle(mouse(Up(Left), 199, 7));
    assert!(h.app().pinned.is_none());
    assert_eq!(h.app().active, 90);
    assert_eq!(h.app().draft, "keep draft");
    key(&mut h, KeyCode::Esc);
    key(&mut h, KeyCode::Char('/'));
    h.handle(Event::Paste("does-not-match".into()));
    h.handle(mouse(Down(Left), 3, 4));
    assert!(h.app().drag.is_none());
}

#[test]
fn an_invalid_drop_or_interruption_clears_all_preview_state() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    let mut h = Harness::new(Chat::new(30), 400, 120);
    for cancel in 0..6 {
        h.resize(400, 120);
        h.handle(mouse(Down(Left), 2, 6));
        h.handle(mouse(Drag(Left), 215, 88));
        assert!(h.snapshot().contains("PIN # engineering"));
        match cancel {
            0 => h.handle(Event::FocusLost),
            1 => key(&mut h, KeyCode::Esc),
            2 => h.resize(240, 60),
            3 => h.handle(mouse(Up(Left), 211, 90)), // left of the target
            4 => h.handle(mouse(Up(Left), 214, 118)), // composer
            _ => h.handle(mouse(Up(Left), 399, 0)),  // app header
        }
        h.handle(mouse(Up(Left), 239, 5));
        assert!(h.app().drag.is_none());
        assert!(h.app().pinned.is_none());
        assert_eq!(h.app().active, 0);
        assert!(h.is_running());
        assert!(!h.snapshot().contains("PIN # "));
    }
    for width in [0, 41, 67, 179] {
        h.resize(width, 12);
        h.handle(mouse(Down(Left), 1, 7));
        h.handle(mouse(Up(Left), width.saturating_sub(1), 7));
        assert!(h.app().pinned.is_none());
    }
}

#[test]
fn moving_the_label_across_both_transcripts_matches_fresh_paints() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui_core::{Terminal, TestBackend};
    let mut app = Chat::new(42);
    app.pinned = Some(1);
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut oracle = Terminal::new(TestBackend::new(400, 120)).unwrap();
    terminal.draw(|f| app.view(f)).unwrap();
    for i in 0..150 {
        let event = match i % 10 {
            0 => mouse(Down(Left), 4, 6 + i % 2),
            9 => mouse(Up(Left), 230, 41),
            turn => mouse(
                Drag(Left),
                [10, 22, 28, 208, 211, 212, 213, 372, 399][turn as usize],
                (i * 29) % 120,
            ),
        };
        if let Some(m) = app.on_event(event) {
            let _ = app.update(m);
        }
        if i % 3 == 0 {
            app.ingest(80);
        }
        terminal.draw(|f| app.view(f)).unwrap();
        // Keep the fast path's own reuse history. The oracle always
        // repaints every channel, header and message from the model.
        let saved = app.pane.take();
        oracle.draw(|f| app.view(f)).unwrap();
        app.pane.set(saved);
        let fast = terminal.backend().buffer().cells();
        let full = oracle.backend().buffer().cells();
        if let Some(cell) = fast.iter().zip(full).position(|(a, b)| a != b) {
            assert_eq!(fast[cell], full[cell], "step {i} cell {cell}");
        }
    }
}

#[test]
fn motion_reuses_controls_while_only_unread_counts_change() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui_core::{Terminal, TestBackend};

    let mut fast = Chat::new(10_000);
    let mut full = Chat::new(10_000);
    let mut fast_screen = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut oracle = Terminal::new(TestBackend::new(400, 120)).unwrap();
    for step in 0..175u16 {
        for app in [&mut fast, &mut full] {
            let event = match step {
                0 => None,
                1 => Some(mouse(Down(Left), 5, 6)),
                64 | 132 => Some(mouse(Up(Left), 350, 60)),
                65 => Some(mouse(Down(Left), 5, 33)),
                133 => Some(Event::from(KeyEvent::char('/'))),
                134 => Some(Event::from(KeyEvent::char('a'))),
                135 => Some(Event::from(KeyEvent::from_code(KeyCode::Esc))),
                100 | 150 | 152 => Some(Event::from(KeyEvent::char(' '))),
                _ => Some(mouse(Drag(Left), (step * 19) % 400, (step * 17) % 120)),
            };
            if let Some(msg) = event.and_then(|e| app.on_event(e)) {
                let _ = app.update(msg);
            }
            // Change only the badge, including the room being dragged.
            if step % 3 == 0 {
                app.receive(2, 1, "badge");
            }
            if step % 7 == 0 {
                app.receive(500, 1, "hidden");
            }
            if step % 17 == 0 {
                app.receive(29, 1, "visible");
            }
        }
        fast_screen.draw(|f| fast.view(f)).unwrap();
        full.pane.set(None);
        full.controls.set(None);
        oracle.draw(|f| full.view(f)).unwrap();
        let a = fast_screen.backend().buffer().cells();
        let b = oracle.backend().buffer().cells();
        if let Some(i) = a.iter().zip(b).position(|(a, b)| a != b) {
            assert_eq!(a[i], b[i], "step {step} cell {i}");
        }
    }
}

#[test]
fn coalesced_room_changes_clear_visible_badges_even_if_selection_returns() {
    use rstui_core::{Terminal, TestBackend};
    let mut app = Chat::new(10_000);
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    app.receive(2, 1, "first unread");
    terminal.draw(|f| app.view(f)).unwrap();
    assert_eq!(app.channels[2].shown.get(), 1);
    // Both updates run before the next draw. The same room is active
    // and no message arrives, but channel 2 no longer has unread mail.
    app.open(2);
    app.open(0);
    terminal.draw(|f| app.view(f)).unwrap();
    assert_eq!(app.channels[2].shown.get(), 0);
    let actual = terminal.backend().buffer().cells().to_owned();
    app.pane.set(None);
    app.controls.set(None);
    terminal.draw(|f| app.view(f)).unwrap();
    assert!(terminal.backend().buffer().cells() == actual);
}

#[test]
fn delivery_draw_after_resize_rejects_the_old_pin_gesture() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui_core::{Terminal, TestBackend};
    let mut h = Harness::new(Chat::new(100), 400, 120);
    h.handle(mouse(Down(Left), 5, 5));
    h.handle(mouse(Drag(Left), 214, 17));
    assert!(h.snapshot().contains("PIN #"));
    let mut terminal = Terminal::new(TestBackend::new(240, 80)).unwrap();
    let rendered = terminal.draw(|frame| h.app().view(frame)).unwrap();
    let text: String = rendered.buffer.cells().iter().map(|c| c.symbol).collect();
    assert!(!text.contains("PIN #"));
    assert!(!text.contains("Drag #"));
    h.handle(mouse(Up(Left), 214, 17));
    assert_eq!(h.app().pinned, None);
    assert!(h.app().drag.is_none());
}

#[test]
fn changing_pane_width_keeps_only_the_common_message_columns() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui_core::{Terminal, TestBackend};

    let long = "d".repeat(BODY_BYTES);
    let utf8 = "aβ".repeat(BODY_BYTES);
    // At 283 the left pane is one cell too narrow to guarantee that
    // all bodies fit. At 284 it fits exactly, including its right pad.
    for (width, height) in [
        (180, 9),
        (181, 18),
        (282, 33),
        (283, 42),
        (284, 42),
        (285, 43),
        (400, 120),
    ] {
        let mut app = Chat::new(10);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut reference = Terminal::new(TestBackend::new(width, height)).unwrap();
        let edge = pointer::divider(width);
        let y = height / 2;
        for i in 0..height {
            app.receive(0, 2, if i % 2 == 0 { &long } else { &utf8 });
        }

        let mut check = |app: &Chat| {
            terminal.draw(|f| app.view(f)).unwrap();
            let pane = app.pane.take();
            let label = app.label.take();
            let controls = app.controls.take();
            reference.draw(|f| app.view(f)).unwrap();
            app.pane.set(pane);
            app.label.set(label);
            app.controls.set(controls);
            let fast = terminal.backend().buffer().cells();
            let full = reference.backend().buffer().cells();
            if let Some(i) = fast.iter().zip(full).position(|(a, b)| a != b) {
                assert_eq!(fast[i], full[i], "{width}x{height} cell {i}");
            }
        };
        check(&app);
        // Commit directly from above the active messages, astride the
        // divider and entirely to its right. Also scroll between paints.
        for x in [41, edge - 10, edge, width - 2] {
            for changed in [false, true] {
                for event in [
                    mouse(Down(Left), 5, 6),
                    mouse(Drag(Left), x, y),
                    mouse(Up(Left), edge, y),
                ] {
                    if let Some(msg) = app.on_event(event) {
                        let _ = app.update(msg);
                    }
                    if changed && app.pinned.is_some() {
                        app.receive(0, 3, &long);
                    }
                    check(&app);
                }
                assert_eq!(app.pinned, Some(2));
                let _ = app.key(KeyCode::Char('p'));
                if changed {
                    app.receive(0, 4, &utf8);
                }
                check(&app);
                assert_eq!(app.pinned, None);
            }
        }
    }
}

#[test]
fn rolling_messages_keep_padding_clean_under_the_drag_label() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui_core::{Terminal, TestBackend};
    let full = "w".repeat(BODY_BYTES);
    let unicode = "🦀界".repeat(16);
    for (w, h) in [(143, 30), (283, 48), (400, 120), (580, 121)] {
        let mut app = Chat::new(60);
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut oracle = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut check = |app: &Chat| {
            terminal.draw(|frame| app.view(frame)).unwrap();
            let saved = (
                app.pane.take(),
                app.label.take(),
                app.controls.take(),
                app.drawn_bytes.take(),
            );
            oracle.draw(|frame| app.view(frame)).unwrap();
            app.pane.set(saved.0);
            app.label.set(saved.1);
            app.controls.set(saved.2);
            app.drawn_bytes.set(saved.3);
            let a = terminal.backend().buffer().cells();
            let b = oracle.backend().buffer().cells();
            if let Some(i) = a.iter().zip(b).position(|(a, b)| a != b) {
                assert_eq!(
                    a[i],
                    b[i],
                    "{w}x{h} at row {} column {}",
                    i / usize::from(w),
                    i % usize::from(w)
                );
            }
        };
        check(&app);
        let send = |app: &mut Chat, kind, x, y| {
            if let Some(message) = app.on_event(mouse(kind, x, y)) {
                let _ = app.update(message);
            }
        };
        for pinned in [None, Some(1), None] {
            app.pinned = pinned;
            check(&app);
            send(&mut app, Down(Left), 5, 6);
            check(&app);
            for (j, text) in ["short", &unicode, &full, "end"].into_iter().enumerate() {
                let right = 24 + 2 + 17 + u16::from(app.drawn_bytes.get());
                for x in [
                    (right - 8).min(w - 2),
                    right.min(w - 2),
                    w - 3,
                    (w / 2) + 24,
                ] {
                    send(&mut app, Drag(Left), x, h / 2);
                    check(&app);
                    for _ in 0..=j {
                        app.receive(0, 1, text);
                        if x % 2 == 0 {
                            app.receive(1, 2, text);
                        }
                    }
                    send(&mut app, Drag(Left), 43, h / 2 + 2);
                    check(&app);
                }
            }
            for _ in 0..HISTORY + 4 {
                app.receive(0, 3, "");
            }
            send(&mut app, Up(Left), w - 4, h / 2);
            check(&app);
        }
    }
}

#[test]
fn a_drag_can_cover_two_independently_scrolling_post_histories() {
    use MouseButton::Left;
    use MouseEventKind::{Down, Drag, Up};
    use rstui_core::{Terminal, TestBackend};

    let mut app = Chat::new(42);
    app.pinned = Some(1);
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut oracle = Terminal::new(TestBackend::new(400, 120)).unwrap();
    for i in 0..HISTORY {
        app.receive(1, 5, POSTS[i % POSTS.len()]);
    }
    let mut check = |app: &Chat| {
        terminal.draw(|frame| app.view(frame)).unwrap();
        let saved = (app.pane.take(), app.label.take(), app.controls.take());
        oracle.draw(|frame| app.view(frame)).unwrap();
        app.pane.set(saved.0);
        app.label.set(saved.1);
        app.controls.set(saved.2);
        let shown = terminal.backend().buffer().cells();
        let expected = oracle.backend().buffer().cells();
        if let Some(i) = shown.iter().zip(expected).position(|(a, b)| a != b) {
            assert_eq!(shown[i], expected[i], "row {} column {}", i / 400, i % 400);
        }
    };
    check(&app);
    let edge = pointer::divider(400);
    let start = app.on_event(mouse(Down(Left), 5, 6)).unwrap();
    let _ = app.update(start);
    for y in [1, 4, 5, 44, 116, 117] {
        for (left, right) in [(1, 3), (2, 0), (0, 1), (0, 0), (0, 120)] {
            let move_label = app.on_event(mouse(Drag(Left), edge - 10, y)).unwrap();
            let _ = app.update(move_label);
            check(&app);
            for _ in 0..left {
                app.receive(0, 1, "left post");
            }
            for _ in 0..right {
                app.receive(1, 2, "right post");
            }
            let move_away = app.on_event(mouse(Drag(Left), 52, 53)).unwrap();
            let _ = app.update(move_away);
            check(&app);
        }
    }
    let drop = app.on_event(mouse(Up(Left), 304, 90)).unwrap();
    let _ = app.update(drop);
    check(&app);

    for step in 0..25 {
        let previous = app.received;
        pointer::playback::<true>(&mut app, step);
        assert_eq!(app.received, previous + BATCH as u64);
        check(&app);
    }
}
