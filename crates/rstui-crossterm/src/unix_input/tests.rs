use super::decode::Decoder;
use crossterm::event::{
    Event, KeyCode as K, KeyEvent, KeyEventKind as Action, KeyModifiers as M, MouseButton as B,
    MouseEvent, MouseEventKind as Mouse,
};

fn key(code: K, mods: M) -> Event {
    Event::Key(KeyEvent::new(code, mods))
}

fn mouse(kind: Mouse, modifiers: M, column: u16, row: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        modifiers,
        column,
        row,
    })
}

fn chunks(stream: &[u8], lengths: &[usize]) -> Vec<Event> {
    let mut decoder = Decoder::default();
    let mut events = vec![];
    let mut start = 0;
    for &n in lengths.iter().chain([stream.len()].iter()) {
        let part = &stream[start..(start + n).min(stream.len())];
        for piece in part.chunks(1024) {
            decoder.spare()[..piece.len()].copy_from_slice(piece);
            decoder.advance(piece.len());
            while let Some(event) = decoder.pop() {
                events.push(event);
            }
        }
        start += part.len();
    }
    if let Some(event) = decoder.escape() {
        events.push(event);
    }
    events
}

fn check(bytes: &[u8], events: &[Event]) {
    for i in 0..=bytes.len() {
        assert_eq!(chunks(bytes, &[i]), events, "split at {i}");
    }
    assert_eq!(chunks(bytes, &vec![1; bytes.len()]), events);
}

#[test]
fn legacy_and_enhanced_keys_at_every_boundary() {
    check(
        b"\x1b[5A\x1b[;2C",
        &[key(K::Up, M::CONTROL), key(K::Right, M::SHIFT)],
    );
    check(
        b"\0\x01\x03\x08\t\n\r\x1c\x1f\x7fA\x1bx\x1b\x03\x1b",
        &[
            key(K::Char(' '), M::CONTROL),
            key(K::Char('a'), M::CONTROL),
            key(K::Char('c'), M::CONTROL),
            key(K::Char('h'), M::CONTROL),
            key(K::Tab, M::NONE),
            key(K::Char('j'), M::CONTROL),
            key(K::Enter, M::NONE),
            key(K::Char('4'), M::CONTROL),
            key(K::Char('7'), M::CONTROL),
            key(K::Backspace, M::NONE),
            key(K::Char('A'), M::SHIFT),
            key(K::Char('x'), M::ALT),
            key(K::Char('c'), M::ALT | M::CONTROL),
            key(K::Esc, M::NONE),
        ],
    );
    check(
        "🎵éÉ\x1b界\x1b\x1b[A".as_bytes(),
        &[
            key(K::Char('🎵'), M::NONE),
            key(K::Char('é'), M::NONE),
            key(K::Char('É'), M::SHIFT),
            key(K::Char('界'), M::ALT),
            key(K::Esc, M::NONE),
            key(K::Up, M::NONE),
        ],
    );
    check(
        b"\x1b[24~\x1bOP\x1bOR\x1b[[D\x1b[7~\x1b[5;6~\x1b[1;3D\x1b[Z\x1b[2~",
        &[
            key(K::F(12), M::NONE),
            key(K::F(1), M::NONE),
            key(K::F(3), M::NONE),
            key(K::F(4), M::NONE),
            key(K::Home, M::NONE),
            key(K::PageUp, M::CONTROL | M::SHIFT),
            key(K::Left, M::ALT),
            key(K::BackTab, M::SHIFT),
            key(K::Insert, M::NONE),
        ],
    );
    check(b"\x1b[97:65:97;6:2u\x1b[1;9:3C\x1b[13;5u\x1b[9;2u\x1b[57420u\x1b[57376u\x1b[57441;2u\x1b[27;3;56~", &[
        Event::Key(KeyEvent::new_with_kind(K::Char('A'),M::CONTROL,Action::Repeat)),
        Event::Key(KeyEvent::new_with_kind(K::Right,M::SUPER,Action::Release)),
        key(K::Enter,M::CONTROL),key(K::BackTab,M::SHIFT),key(K::Down,M::NONE),
        key(K::F(13),M::NONE),key(K::Char('8'),M::ALT)]);
}

#[test]
fn mouse_and_focus_at_every_boundary() {
    check(
        b"\x1b[I\x1b[<1;1;1M\x1b[<61;400;120M\x1b[<1;65535;65535m\x1b[O",
        &[
            Event::FocusGained,
            mouse(Mouse::Down(B::Middle), M::NONE, 0, 0),
            mouse(
                Mouse::Drag(B::Middle),
                M::SHIFT | M::CONTROL | M::ALT,
                399,
                119,
            ),
            mouse(Mouse::Up(B::Middle), M::NONE, 65534, 65534),
            Event::FocusLost,
        ],
    );
    check(
        b"\x1b[<35;1;9M\x1b[<64;3;1M\x1b[<65;14;5M\x1b[<66;11;3M\x1b[<67;3;5M",
        &[
            mouse(Mouse::Moved, M::NONE, 0, 8),
            mouse(Mouse::ScrollUp, M::NONE, 2, 0),
            mouse(Mouse::ScrollDown, M::NONE, 13, 4),
            mouse(Mouse::ScrollLeft, M::NONE, 10, 2),
            mouse(Mouse::ScrollRight, M::NONE, 2, 4),
        ],
    );
    check(
        b"\x1b[M !!\x1b[M#\xff\x82\x1b[34;13;26M\x1b[<34;28;86M\x1b[<2;26;16m",
        &[
            mouse(Mouse::Down(B::Left), M::NONE, 0, 0),
            mouse(Mouse::Up(B::Left), M::NONE, 222, 97),
            mouse(Mouse::Down(B::Right), M::NONE, 12, 25),
            mouse(Mouse::Drag(B::Right), M::NONE, 27, 85),
            mouse(Mouse::Up(B::Right), M::NONE, 25, 15),
        ],
    );
}

#[test]
fn paste_consumes_only_the_delimited_text_and_is_not_logged() {
    check(
        b"\x1b[200~\x1b[201~\x1b[200~\x03\x1b[201\x1b[<1;2;3M\xff\x1b[201~z",
        &[
            Event::Paste(String::new()),
            Event::Paste("\x03\x1b[201\x1b[<1;2;3M�".to_string()),
            key(K::Char('z'), M::NONE),
        ],
    );
    let text = "test-private-🔎\n".repeat(2100);
    let stream = format!("\x1b[200~{text}\x1b[201~");
    assert_eq!(chunks(stream.as_bytes(), &[77, 4090]), [Event::Paste(text)]);
    let mut decoder = Decoder::default();
    let secret = b"\x1b[200~private";
    decoder.spare()[..secret.len()].copy_from_slice(secret);
    decoder.advance(secret.len());
    assert!(decoder.pop().is_none());
    assert!(!format!("{decoder:?}").contains("private"));
}

#[test]
fn unsupported_and_invalid_sequences_leave_the_next_report_intact() {
    check(b"\xc2\x1b[1;9R\x1b[?62;4c\x1b[?3u\x1b[<0;65536;1M\x1b[<1;1;0m\x1b[99999999999999~\x1b[4;0~\x1b[1114112u\x1b[1;;99D\x1b[4;\x1b[B",
        &[key(K::Down,M::NONE)]);
    let stream = format!("\x1b[{}~x", "1".repeat(50_000));
    assert_eq!(
        chunks(stream.as_bytes(), &[125, 10000]),
        [key(K::Char('x'), M::NONE)]
    );
    assert_eq!(chunks(b"\x1b[200~\x03\x1b[201", &[3]), []);
}

#[test]
fn escape_delay_is_bounded_and_zero_is_immediate() {
    use super::escape_delay;
    use std::time::Duration;
    for value in [
        None,
        Some(""),
        Some("-1"),
        Some("1000001"),
        Some("18446744073709551616"),
    ] {
        assert_eq!(escape_delay(value), Duration::from_micros(500));
    }
    assert_eq!(escape_delay(Some("0")), Duration::ZERO);
    assert_eq!(escape_delay(Some("3000")), Duration::from_millis(3));
    assert_eq!(escape_delay(Some("1000000")), Duration::from_secs(1));
}

#[test]
fn probes_do_not_consume_partial_sequences_or_reset_an_escape_deadline() {
    use super::Reader;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    let (mut tx, rx) = UnixStream::pair().unwrap();
    let (mut interrupt, wake) = UnixStream::pair().unwrap();
    wake.set_nonblocking(true).unwrap();
    let mut reader = Reader::new(&rx, &wake, true).unwrap();
    reader.decoder.grace = Duration::from_secs(10);
    let probe = Some(Duration::ZERO);
    tx.write_all(b"\x1b").unwrap();
    assert_eq!(reader.read(probe).unwrap(), None);
    let deadline = reader.deadline().unwrap();
    for _ in 0..8 {
        interrupt.write_all(&[0]).unwrap();
        assert_eq!(reader.read(probe).unwrap(), None);
        assert_eq!(reader.deadline(), Some(deadline));
    }
    tx.write_all(b"[<32;400;").unwrap();
    assert_eq!(reader.read(probe).unwrap(), None);
    assert_eq!(reader.deadline(), None);
    tx.write_all(b"120M\x1b[24~\x1b").unwrap();
    assert_eq!(
        reader.read(probe).unwrap(),
        Some(mouse(Mouse::Drag(B::Left), M::NONE, 399, 119))
    );
    assert_eq!(reader.read(probe).unwrap(), Some(key(K::F(12), M::NONE)));
    reader.decoder.grace = Duration::ZERO;
    assert_eq!(reader.read(probe).unwrap(), Some(key(K::Esc, M::NONE)));
    assert_eq!(reader.deadline(), None);
    assert_eq!(reader.read(probe).unwrap(), None);
    drop(tx);
    assert_eq!(reader.read(None).unwrap(), None);
}

#[test]
fn a_fragment_survives_a_full_read_and_a_shorter_caller_deadline() {
    use super::Reader;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    let (mut tx, rx) = UnixStream::pair().unwrap();
    let (_interrupt, wake) = UnixStream::pair().unwrap();
    let mut reader = Reader::new(&rx, &wake, true).unwrap();
    reader.decoder.grace = Duration::from_secs(10);
    let mut data = [b'a'; 4096];
    data[4095] = 27;
    tx.write_all(&data).unwrap();
    for _ in 0..4095 {
        assert_eq!(reader.read(None).unwrap(), Some(key(K::Char('a'), M::NONE)));
    }
    assert_eq!(reader.read(Some(Duration::from_micros(150))).unwrap(), None);
    assert!(reader.deadline().is_some());
    tx.write_all(b"[24~").unwrap();
    assert_eq!(reader.read(None).unwrap(), Some(key(K::F(12), M::NONE)));
    assert_eq!(reader.deadline(), None);
    reader.decoder.grace = Duration::from_micros(300);
    tx.write_all(b"\x1b").unwrap();
    assert_eq!(
        reader.read(Some(Duration::from_secs(1))).unwrap(),
        Some(key(K::Esc, M::NONE))
    );
}
