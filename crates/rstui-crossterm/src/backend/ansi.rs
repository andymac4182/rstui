//! ANSI primitives for Unix terminals and portable reports. Each sequence is checked against
//! crossterm. Write straight into the frame to avoid formatter dispatch.

#[cfg(not(windows))]
use super::Position;
use super::{Color, CtAttribute};

/// Colour channels and indices are at most 255. One-based screen
/// coordinates are at most 65,536, even for a caller supplying u16::MAX.
#[inline]
fn number(out: &mut Vec<u8>, n: u32) {
    if n >= 100 {
        if n >= 1_000 {
            if n >= 10_000 {
                out.push(b'0' + (n / 10_000) as u8);
            }
            out.push(b'0' + (n / 1_000 % 10) as u8);
        }
        out.push(b'0' + (n / 100 % 10) as u8);
    }
    if n >= 10 {
        out.push(b'0' + (n / 10 % 10) as u8);
    }
    out.push(b'0' + (n % 10) as u8);
}

#[cfg(not(windows))]
#[inline]
pub(super) fn repeat_last(out: &mut Vec<u8>, additional: u32) {
    debug_assert!(additional > 0);
    out.extend_from_slice(b"\x1b[");
    number(out, additional);
    out.push(b'b');
}

/// The run builder supplies only printable ASCII of one style on one row.
/// Look for equal eight-byte chunks. A short, unaligned repetition may
/// pass through unchanged. Always emit the first character literally so
/// REP never depends on an earlier run or a terminal control sequence.
#[cfg(not(windows))]
pub(super) fn repeat(out: &mut Vec<u8>, text: &[u8]) {
    let mut start = 0;
    let mut i = 0;
    while let Some(chunk) = text[i..].first_chunk::<8>() {
        let ch = chunk[0];
        if *chunk != [ch; 8] {
            i += 8;
            continue;
        }
        let mut first = i;
        while first > start && text[first - 1] == ch {
            first -= 1;
        }
        i += 8;
        while text[i..].first_chunk::<8>() == Some(&[ch; 8]) {
            i += 8;
        }
        while text.get(i) == Some(&ch) {
            i += 1;
        }
        out.extend_from_slice(&text[start..=first]);
        repeat_last(out, (i - first - 1) as u32);
        start = i;
    }
    out.extend_from_slice(&text[start..]);
}

#[cfg(not(windows))]
#[inline]
pub(super) fn move_to(out: &mut Vec<u8>, pos: Position) {
    out.extend_from_slice(b"\x1b[");
    number(out, u32::from(pos.y) + 1);
    out.push(b';');
    number(out, u32::from(pos.x) + 1);
    out.push(b'H');
}

/// Move within the same line. Use the absolute column so gaps following
/// multibyte text do not depend on a display width calculation.
#[cfg(not(windows))]
#[inline]
pub(super) fn column(out: &mut Vec<u8>, x: u16) {
    out.extend_from_slice(b"\x1b[");
    number(out, u32::from(x) + 1);
    out.push(b'G');
}

// Vertical rules, highlights and dividers often repeat at the same x
// on successive rows. Only step back over a known printable sequence.
// Never depend on whether writing the final column wrapped the cursor.
#[cfg(not(windows))]
#[inline]
pub(super) fn reposition(
    out: &mut Vec<u8>,
    last: Position,
    pos: Position,
    known_column: bool,
    right: u16,
) {
    if last.y == pos.y && last.x < pos.x {
        return column(out, pos.x);
    }
    if pos.y.checked_sub(1) == Some(last.y) && known_column && last.x < right.saturating_sub(1) {
        if let Some(back @ 0..=3) = (last.x + 1).checked_sub(pos.x) {
            out.extend_from_slice(&b"\x08\x08\x08\x1b[B"[3 - usize::from(back)..]);
            return;
        }
    }
    move_to(out, pos);
}

#[inline]
fn parameter(out: &mut Vec<u8>, prefix: u8, color: Color) {
    out.push(prefix);
    match color {
        Color::Reset => out.push(b'9'),
        Color::Rgb(r, g, b) => {
            out.extend_from_slice(b"8;2;");
            number(out, r.into());
            out.push(b';');
            number(out, g.into());
            out.push(b';');
            number(out, b.into());
        }
        other => {
            out.extend_from_slice(b"8;5;");
            number(out, other.to_indexed().into());
        }
    }
}

/// Emit only changed channels. Combine simultaneous changes into one SGR.
pub(super) fn colors(out: &mut Vec<u8>, fg: Option<Color>, bg: Option<Color>) {
    if fg.is_none() && bg.is_none() {
        return;
    }
    out.extend_from_slice(b"\x1b[");
    if let Some(color) = fg {
        parameter(out, b'3', color);
    }
    if let Some(color) = bg {
        if fg.is_some() {
            out.push(b';');
        }
        parameter(out, b'4', color);
    }
    out.push(b'm');
}

/// SetAttribute in crossterm 0.29 builds a String for every attribute.
pub(super) fn attribute(attr: CtAttribute) -> Option<&'static [u8]> {
    use CtAttribute::*;
    Some(match attr {
        Reset => b"\x1b[0m",
        Bold => b"\x1b[1m",
        Dim => b"\x1b[2m",
        Italic => b"\x1b[3m",
        Underlined => b"\x1b[4m",
        SlowBlink => b"\x1b[5m",
        RapidBlink => b"\x1b[6m",
        Reverse => b"\x1b[7m",
        Hidden => b"\x1b[8m",
        CrossedOut => b"\x1b[9m",
        NormalIntensity => b"\x1b[22m",
        NoItalic => b"\x1b[23m",
        NoUnderline => b"\x1b[24m",
        NoBlink => b"\x1b[25m",
        NoReverse => b"\x1b[27m",
        NoHidden => b"\x1b[28m",
        NotCrossedOut => b"\x1b[29m",
        _ => return None,
    })
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::super::{CtColors, MoveTo, SetAttribute, SetColors, to_crossterm_color};
    use super::*;

    #[test]
    fn relative_positioning_requires_a_known_column_before_the_margin() {
        let mut out = Vec::new();
        let last = Position::new(105, 81);
        for back in 0..4 {
            out.clear();
            reposition(&mut out, last, Position::new(106 - back, 82), true, 400);
            assert_eq!(out, &b"\x08\x08\x08\x1b[B"[3 - usize::from(back)..]);
        }
        for (from, to, known, edge) in [
            (last, Position::new(104, 82), false, 400),
            (last, Position::new(104, 82), true, 106),
            (last, Position::new(104, 82), true, 0),
            (last, Position::new(102, 82), true, 400),
            (last, Position::new(104, 83), true, 400),
            (last, Position::new(104, 80), true, 400),
            (
                Position::new(0, 0),
                Position::new(u16::MAX, 1),
                true,
                u16::MAX,
            ),
            (Position::new(0, u16::MAX), Position::new(0, 0), true, 1),
        ] {
            out.clear();
            reposition(&mut out, from, to, known, edge);
            let mut absolute = Vec::new();
            move_to(&mut absolute, to);
            assert_eq!(out, absolute);
        }
    }

    #[test]
    fn unicode_loses_relative_position_until_an_absolute_move() {
        use super::super::{Backend, Buffer, Cell, CrosstermBackend};
        use rstui_core::Rect;
        let area = Rect::new(0, 0, 400, 12);
        let old = Buffer::filled(area, Cell::EMPTY);
        let mut new = old.clone();
        for (row, s) in ["  ", "  ", "表x", "  ", "  ", "│ ", "  ", "  "]
            .iter()
            .enumerate()
        {
            for (x, ch) in s.chars().enumerate() {
                *new.get_mut(Position::new(150 + x as u16, row as u16))
                    .unwrap() = Cell {
                    symbol: ch,
                    fg: Color::Red,
                    ..Cell::EMPTY
                };
            }
        }
        let mut backend = CrosstermBackend::new(Vec::new()).with_scroll_regions(true);
        backend.draw_diff(&old, &new).unwrap();
        let bytes = &backend.frame;
        for row in [4, 7] {
            let command = format!("\x1b[{row};151H");
            assert!(
                bytes
                    .windows(command.len())
                    .any(|b| b == command.as_bytes())
            );
        }
        assert_eq!(
            bytes.windows(5).filter(|b| b == b"\x08\x08\x1b[B").count(),
            5
        );
    }

    #[test]
    fn repeats_count_additional_cells_and_preserve_both_neighbors() {
        let mut out = Vec::new();
        repeat(&mut out, b"abc       !");
        assert_eq!(out, b"abc       !");
        for offset in 0..8 {
            for n in [16, 17, 99, 100, 101, 399, 2048] {
                let prefix = &"abcdefg"[..offset];
                let text = format!("{prefix}{}xxxxxxxx!", " ".repeat(n));
                out.clear();
                repeat(&mut out, text.as_bytes());
                let expected = format!("{prefix} \x1b[{}bx\x1b[7b!", n - 1);
                assert_eq!(out, expected.as_bytes());
                assert!(out.len() < text.len());
            }
        }
        out.clear();
        repeat(&mut out, &[b' '; 400]);
        assert_eq!(out, b" \x1b[399b");
    }

    #[test]
    fn graphic_rep_counts_columns_and_never_joins_styles_or_unchanged_cells() {
        use super::super::{Backend, Buffer, CrosstermBackend, RepeatMode};
        use rstui_core::{Rect, Style};

        if crossterm::style::Colored::ansi_color_disabled_memoized() {
            return;
        }
        let area = Rect::new(0, 0, 32, 4);
        let mut old = Buffer::empty(area);
        let mut current = Buffer::empty(area);
        let style = Style::new().fg(Color::Rgb(1, 2, 3));
        current.paint_region(Rect::new(0, 0, 32, 1), '━', style);
        current.paint_region(Rect::new(0, 1, 32, 1), '▀', style);
        current.paint_region(Rect::new(0, 2, 32, 1), 'ü', style);
        current.paint_region(Rect::new(0, 3, 32, 1), ' ', style);
        old.set_cell(Position::new(12, 0), '━', style);
        current.set_style(Rect::new(7, 1, 25, 1), Style::new().fg(Color::Blue));
        let paint = |repeat| {
            let mut backend = CrosstermBackend::new(Vec::new()).with_repeat_mode(repeat);
            backend.draw_diff(&old, &current).unwrap();
            String::from_utf8(backend.writer().clone()).unwrap()
        };
        let ascii = paint(RepeatMode::Ascii);
        let graphics = paint(RepeatMode::Graphics);
        assert!(ascii.contains(" \x1b[31b"));
        assert_eq!(ascii.matches('━').count(), 31);
        assert_eq!(ascii.matches('▀').count(), 32);
        assert_eq!(graphics.matches('ü').count(), 32);
        let mut expanded = graphics;
        for (symbol, len) in [('━', 12), ('━', 19), ('▀', 7), ('▀', 25)] {
            let code = format!("{symbol}\x1b[{}b", len - 1);
            assert!(
                expanded.contains(&code),
                "expected {code:?} in {expanded:?}"
            );
            expanded = expanded.replace(&code, &symbol.to_string().repeat(len));
        }
        assert_eq!(expanded, ascii);
    }

    #[test]
    fn rep_is_opt_in_and_cannot_cross_styles_rows_or_non_ascii_cells() {
        use super::super::{Backend, Cell, CrosstermBackend};
        if crossterm::style::Colored::ansi_color_disabled_memoized() {
            return;
        }
        let a = Cell {
            symbol: 'a',
            ..Cell::default()
        };
        let b = Cell {
            bg: Color::Blue,
            ..a
        };
        let edge = Cell { symbol: '│', ..a };
        let run = (0..2)
            .flat_map(|y| (0..24).map(move |x| Position::new(x, y)))
            .map(|pos| {
                (
                    pos,
                    match pos.x {
                        0..=7 => &a,
                        8..=15 => &b,
                        _ => &edge,
                    },
                )
            });
        let mut plain = CrosstermBackend::new(Vec::new()).with_scroll_regions(true);
        plain.draw(run.clone()).unwrap();
        let mut compact = CrosstermBackend::new(Vec::new()).with_repeat_chars(true);
        compact.draw(run).unwrap();
        let before = std::str::from_utf8(plain.writer()).unwrap();
        let after = std::str::from_utf8(compact.writer()).unwrap();
        assert!(!before.contains("\x1b[7b"));
        assert_eq!(after.matches("a\x1b[7b").count(), 4);
        assert_eq!(after.matches('│').count(), 16);
        assert_eq!(after.replace("a\x1b[7b", "aaaaaaaa"), before);
    }

    #[test]
    fn encodes_screen_coordinates_in_one_based_order() {
        let mut out = Vec::new();
        for x in [0, 8, 9, 10, 98, 99, 100, 998, 999, 1000, 10_000, 65_534] {
            out.clear();
            column(&mut out, x);
            assert_eq!(
                out,
                crossterm::cursor::MoveToColumn(x).to_string().as_bytes()
            );
            for y in [0, 319, 12345, 65_534] {
                out.clear();
                move_to(&mut out, Position::new(x, y));
                assert_eq!(out, MoveTo(x, y).to_string().as_bytes());
            }
        }
        out.clear();
        move_to(&mut out, Position::new(u16::MAX, u16::MAX));
        assert_eq!(out, b"\x1b[65536;65536H");
    }

    #[test]
    fn colors_match_crossterm_for_changed_channels() {
        if crossterm::style::Colored::ansi_color_disabled_memoized() {
            return;
        }
        let mut out = Vec::new();
        for i in 0..=255 {
            let options = [
                None,
                Some(Color::Reset),
                Some(Color::Indexed(i)),
                Some(Color::Rgb(255 - i, 42, i)),
                Some(Color::Gray),
                Some(Color::LightMagenta),
            ];
            for fg in options {
                for bg in options {
                    out.clear();
                    colors(&mut out, fg, bg);
                    let command = SetColors(CtColors {
                        foreground: fg.map(to_crossterm_color),
                        background: bg.map(to_crossterm_color),
                    });
                    assert_eq!(out, command.to_string().as_bytes());
                }
            }
        }
    }

    #[test]
    fn attributes_match_crossterm() {
        for a in CtAttribute::iterator() {
            if let Some(encoded) = attribute(a) {
                assert_eq!(encoded, SetAttribute(a).to_string().as_bytes());
            }
        }
    }
}
