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
