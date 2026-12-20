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
    for room in &chat.channels {
        assert_eq!(room.posts.len(), HISTORY);
        assert!(room.posts.front().unwrap().id < room.posts.back().unwrap().id);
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
    assert_eq!(chat.received, 55 + 4096);
    for _ in 0..15 {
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
