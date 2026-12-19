//! A solid run plus its fractional leading edge. Positions count from
//! the left for horizontal bars and from the bottom for vertical bars.
//! Patch the background underneath and clip each rectangle once.

use rstui_core::{Buffer, Line, Position, Rect, Style};

pub(super) const HORIZONTAL_EIGHTHS: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
pub(super) const VERTICAL_EIGHTHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub(super) fn horizontal(
    buf: &mut Buffer,
    area: Rect,
    start: u16,
    end: u16,
    eighths: u16,
    style: Style,
) {
    let right = area.x.saturating_add(end).min(area.right());
    let x = area.x.saturating_add(start);
    if x < right {
        buf.paint_region(Rect::new(x, area.y, right - x, area.height), '█', style);
    }
    if eighths != 0 && right < area.right() {
        buf.paint_region(
            Rect::new(right, area.y, 1, area.height),
            HORIZONTAL_EIGHTHS[usize::from(eighths - 1)],
            style,
        );
    }
}

pub(super) fn vertical(
    buf: &mut Buffer,
    area: Rect,
    start: u16,
    end: u16,
    eighths: u16,
    style: Style,
) {
    let bottom = area.bottom().saturating_sub(start);
    let y = area.bottom().saturating_sub(end).max(area.y);
    if y < bottom {
        buf.paint_region(Rect::new(area.x, y, area.width, bottom - y), '█', style);
    }
    if eighths != 0 && y > area.top() {
        buf.paint_region(
            Rect::new(area.x, y - 1, area.width, 1),
            VERTICAL_EIGHTHS[usize::from(eighths - 1)],
            style,
        );
    }
}

/// Draw a styled label without scanning clipped spans.
pub(super) fn label(buf: &mut Buffer, line: &Line, base: Style, left: u16, y: u16, right: u16) {
    let style = base.patch(line.style);
    buf.set_runs(
        Position::new(left, y),
        right.saturating_sub(left),
        0,
        line.spans
            .iter()
            .map(|span| (span.content.as_ref(), style.patch(span.style))),
    );
}
