//! Inline terminal reports and recordings from a complete buffer.

use super::{CrosstermBackend, ansi, modifier_changes};
use rstui_core::{Buffer, Color, ColorLevel, Modifier};
use std::io::{self, Write};

/// Print one complete buffer at the current line on stdout.
///
/// This uses [`CrosstermBackend::detect_color_level`]. Pipes and
/// `NO_COLOR` get plain text unless `FORCE_COLOR` overrides the setting.
/// For repeated output, reuse a [`CrosstermBackend`] and call
/// [`CrosstermBackend::write_snapshot`] on each frame.
///
/// ```no_run
/// use rstui_core::{Buffer, Color, Position, Rect, Style};
/// let mut report = Buffer::empty(Rect::new(0, 0, 20, 1));
/// report.set_str(Position::ORIGIN, "Build passed", Style::new().fg(Color::Green));
/// rstui_crossterm::print_snapshot(&report)?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn print_snapshot(buffer: &Buffer) -> io::Result<()> {
    let color = CrosstermBackend::<io::Stdout>::detect_color_level();
    let mut backend = CrosstermBackend::new(io::stdout().lock()).with_color_level(color);
    backend.write_snapshot(buffer)?;
    backend.writer_mut().flush()
}

impl<W: Write> CrosstermBackend<W> {
    /// Write all cells as newline-terminated UTF-8 rows, retaining spaces.
    ///
    /// No cursor movement, screen clearing, raw mode, or terminal queries
    /// are involved. This is suitable for an inline report or a file. Use
    /// it outside a running interactive terminal, whose diff assumes the
    /// previous screen is still in place. The caller controls flushing.
    ///
    /// Colors use the configured level. [`ColorLevel::NoColor`] omits all
    /// escapes. Styled lines reset their attributes before the newline.
    /// Hidden cells become spaces and control characters become U+FFFD.
    /// The encoding buffer is reused across calls.
    ///
    /// ```
    /// use rstui_core::{Buffer, ColorLevel, Rect};
    /// use rstui_crossterm::CrosstermBackend;
    /// let mut out = CrosstermBackend::new(Vec::new()).with_color_level(ColorLevel::NoColor);
    /// out.write_snapshot(&Buffer::empty(Rect::new(10, 5, 2, 1)))?;
    /// assert_eq!(out.writer(), b"  \n");
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn write_snapshot(&mut self, buffer: &Buffer) -> io::Result<()> {
        let out = &mut self.frame;
        out.clear();
        let area = buffer.area();
        let plain = self.color == ColorLevel::NoColor;
        let width = usize::from(area.right() - area.x);
        let height = usize::from(area.bottom() - area.y);
        out.reserve((width + 1) * height);
        for y in area.top()..area.bottom() {
            let mut fg = Color::Reset;
            let mut bg = Color::Reset;
            let mut attributes = Modifier::EMPTY;
            for cell in buffer.row_slice(y, area.left()..area.right()) {
                if !plain {
                    if attributes != cell.modifier {
                        modifier_changes(attributes, cell.modifier, |attribute| {
                            let code = ansi::attribute(attribute)
                                .ok_or_else(|| io::Error::from(io::ErrorKind::Unsupported))?;
                            out.extend_from_slice(code);
                            Ok(())
                        })?;
                        attributes = cell.modifier;
                    }
                    let next_fg = cell.fg.degrade(self.color);
                    let next_bg = cell.bg.degrade(self.color);
                    if next_fg != fg || next_bg != bg {
                        ansi::colors(
                            out,
                            (next_fg != fg).then_some(next_fg),
                            (next_bg != bg).then_some(next_bg),
                        );
                        (fg, bg) = (next_fg, next_bg);
                    }
                }
                let symbol = if cell.modifier.contains(Modifier::HIDDEN) {
                    ' '
                } else if cell.symbol.is_control() {
                    char::REPLACEMENT_CHARACTER
                } else {
                    cell.symbol
                };
                if symbol.is_ascii() {
                    out.push(symbol as u8);
                } else {
                    out.extend_from_slice(symbol.encode_utf8(&mut [0; 4]).as_bytes());
                }
            }
            if fg != Color::Reset || bg != Color::Reset || attributes != Modifier::EMPTY {
                out.extend_from_slice(b"\x1b[0m");
            }
            out.push(b'\n');
        }
        self.writer.write_all(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Position, Rect, Style};

    #[test]
    fn plain_sanitizes_controls_and_hides_content_at_any_origin() {
        let mut b = Buffer::empty(Rect::new(7, 4, 5, 2));
        let cells = b.row_slice_mut(4, 7..12);
        for (cell, ch) in cells.iter_mut().zip(['λ', '\x1b', '\n', '\u{9b}', '?']) {
            cell.symbol = ch;
            cell.fg = Color::Blue;
            cell.modifier = Modifier::BOLD;
        }
        cells[4].modifier = Modifier::HIDDEN;
        let mut out = CrosstermBackend::new(Vec::new()).with_color_level(ColorLevel::NoColor);
        out.write_snapshot(&b).unwrap();
        assert_eq!(out.writer(), "λ��� \n     \n".as_bytes());
        let mut styled = CrosstermBackend::new(Vec::new());
        styled.write_snapshot(&b).unwrap();
        let report = std::str::from_utf8(styled.writer()).unwrap();
        assert!(report.contains("λ���"));
        assert!(!report.contains('?'));
        assert_eq!(report.lines().count(), 2);
    }

    #[test]
    fn emits_changed_channels_only_and_resets_each_styled_line() {
        let mut b = Buffer::empty(Rect::new(0, 0, 3, 2));
        let style = Style::new()
            .fg(Color::Rgb(0, 105, 255))
            .bg(Color::Indexed(97));
        b.set_str(Position::ORIGIN, "ab", style);
        b.set_str(Position::new(2, 0), "c", style.bg(Color::Green));
        b.set_str(Position::new(2, 1), "d", style);
        let mut out = CrosstermBackend::new(Vec::new());
        out.write_snapshot(&b).unwrap();
        assert_eq!(out.writer(), b"\x1b[38;2;0;105;255;48;5;97mab\x1b[48;5;2mc\x1b[0m\n  \x1b[38;2;0;105;255;48;5;97md\x1b[0m\n");
    }

    #[test]
    fn palettes_degrade_before_comparing_adjacent_cells() {
        let mut b = Buffer::empty(Rect::new(0, 0, 3, 1));
        let color = Color::Rgb(255, 0, 0);
        for level in [ColorLevel::Ansi16, ColorLevel::Ansi256] {
            let index = color.degrade(level).to_indexed();
            b.set_str(Position::ORIGIN, "a", Style::new().fg(color));
            b.set_str(
                Position::new(1, 0),
                "b",
                Style::new().fg(Color::Indexed(index)),
            );
            let mut out = CrosstermBackend::new(Vec::new()).with_color_level(level);
            out.write_snapshot(&b).unwrap();
            assert_eq!(
                *out.writer(),
                format!("\x1b[38;5;{index}mab\x1b[39m \n").as_bytes()
            );
        }
    }

    #[test]
    fn intensity_reset_preserves_dim_and_buffer_reuse_appends_only_new_rows() {
        let mut b = Buffer::empty(Rect::new(0, 0, 2, 1));
        let cells = b.row_slice_mut(0, 0..2);
        cells[0].modifier = Modifier::BOLD.union(Modifier::DIM);
        cells[1].modifier = Modifier::DIM;
        let mut out = CrosstermBackend::new(Vec::new());
        out.write_snapshot(&b).unwrap();
        let capacity = out.frame.capacity();
        out.write_snapshot(&Buffer::empty(Rect::new(1, 2, 3, 0)))
            .unwrap();
        out.write_snapshot(&Buffer::empty(Rect::new(0, 0, 1, 1)))
            .unwrap();
        assert_eq!(out.frame.capacity(), capacity);
        assert_eq!(out.writer(), b"\x1b[1m\x1b[2m \x1b[22m\x1b[2m \x1b[0m\n \n");
    }

    #[test]
    fn errors_propagate_for_short_writers() {
        let mut storage = [0; 1];
        let mut out = CrosstermBackend::new(&mut storage[..]);
        let err = out
            .write_snapshot(&Buffer::empty(Rect::new(0, 0, 1, 1)))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WriteZero);
    }
}
