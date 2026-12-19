//! Prepared cell ranges shared by read-only text viewers.

use rstui_core::{Buffer, Rect, Style};
use std::ops::Range;

/// A style patch in visual coordinates. A column counts one Rust `char`,
/// following rstui's cell model. Use `0..usize::MAX` to mark an entire row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMark {
    /// Zero-based visual row.
    pub row: usize,
    /// Half-open columns in the unclipped row.
    pub columns: Range<usize>,
    /// Style overlay. Later patches take precedence.
    pub style: Style,
}
impl TextMark {
    /// Mark a range of columns on a visual row.
    #[must_use]
    pub fn new(row: usize, columns: Range<usize>, style: Style) -> Self {
        Self {
            row,
            columns,
            style,
        }
    }
    /// Mark a full visual row, including empty cells after its text.
    #[must_use]
    pub fn line(row: usize, style: Style) -> Self {
        Self::new(row, 0..usize::MAX, style)
    }
}

/// Stable row-sorted text annotations. Build at edit or reflow time.
/// Painting costs a binary search plus the marks in the visible rows.
#[derive(Debug, Clone, Default)]
pub struct TextMarks(Vec<TextMark>);
impl TextMarks {
    /// Index the supplied marks. Empty ranges have no effect.
    #[must_use]
    pub fn new(mut marks: Vec<TextMark>) -> Self {
        marks.retain(|mark| !mark.columns.is_empty());
        marks.sort_by_key(|mark| mark.row);
        Self(marks)
    }
    /// Return all the marks on a row in application order.
    #[must_use]
    pub fn row(&self, row: usize) -> &[TextMark] {
        let start = self.0.partition_point(|m| m.row < row);
        let end = self.0[start..].partition_point(|m| m.row == row);
        &self.0[start..start + end]
    }
    /// Patch styles over a painted viewport. The first visible cell
    /// corresponds to `(row, column)` in the document.
    pub fn paint(&self, area: Rect, row: usize, column: usize, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let start = self.0.partition_point(|m| m.row < row);
        for mark in &self.0[start..] {
            let dy = mark.row - row;
            if dy >= usize::from(area.height) {
                break;
            }
            let x = mark.columns.start.saturating_sub(column);
            let right = mark
                .columns
                .end
                .saturating_sub(column)
                .min(usize::from(area.width));
            if x < right {
                buf.set_style(
                    Rect::new(
                        area.x.saturating_add(x as u16),
                        area.y.saturating_add(dy as u16),
                        (right - x) as u16,
                        1,
                    ),
                    mark.style,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Color, Modifier, Position};

    #[test]
    fn clipped_overlapping_marks_keep_their_order() {
        let area = Rect::new(3, 7, 4, 3);
        let mut b = Buffer::empty(area);
        let a = Style::new().fg(Color::Blue);
        let u = Style::new().fg(Color::Red).add_modifier(Modifier::BOLD);
        let m = TextMarks::new(vec![
            TextMark::line(usize::MAX, a),
            TextMark::line(5, a),
            TextMark::new(5, 9..11, u),
            TextMark::new(6, 7..7, u),
            TextMark::line(4, u),
        ]);
        assert_eq!(m.row(5).len(), 2);
        assert!(m.row(6).is_empty());
        m.paint(area, 5, 10, &mut b);
        assert_eq!(b.get(Position::new(3, 7)).unwrap().fg, Color::Red);
        assert_eq!(b.get(Position::new(4, 7)).unwrap().fg, Color::Blue);
        assert_eq!(b.get(Position::new(3, 8)).unwrap().fg, Color::Reset);
        m.paint(area, usize::MAX, 0, &mut b);
        assert_eq!(b.get(Position::new(3, 7)).unwrap().fg, Color::Blue);
    }
}
