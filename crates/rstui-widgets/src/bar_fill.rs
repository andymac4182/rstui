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

use crate::BarChartDirection;

/// Position of bars and labels in one chart. Thickness is the requested
/// size of a category. The last visible category can be narrower.
#[derive(Clone, Copy)]
pub(super) struct Bands {
    inner: Rect,
    horizontal: bool,
    thickness: u16,
    stride: usize,
    labels: u16,
}

#[derive(Clone, Copy)]
pub(super) struct Band {
    horizontal: bool,
    plot: Rect,
    label: Rect,
    thickness: u16,
}

impl Bands {
    pub(super) fn new(
        inner: Rect,
        direction: BarChartDirection,
        width: u16,
        gap: u16,
        widths: impl Iterator<Item = usize>,
    ) -> Self {
        let horizontal = direction == BarChartDirection::Horizontal;
        let thickness = width.max(1);
        let labels = if horizontal {
            widths
                .max()
                .unwrap_or_default()
                .min(usize::from(inner.width / 2)) as u16
        } else {
            u16::from(inner.height > 1)
        };
        Self {
            inner,
            horizontal,
            thickness,
            stride: usize::from(thickness) + usize::from(gap),
            labels,
        }
    }

    pub(super) fn at(self, point: Position) -> Option<(usize, Band)> {
        if !self.inner.contains(point) {
            return None;
        }
        let offset = if self.horizontal {
            point.y - self.inner.y
        } else {
            point.x - self.inner.x
        };
        let index = usize::from(offset) / self.stride;
        let band = self.band(index)?;
        (band.plot.contains(point) || band.label.contains(point)).then_some((index, band))
    }

    pub(super) fn band(self, index: usize) -> Option<Band> {
        let mut plot = self.inner;
        let mut label = self.inner;
        let offset = index.checked_mul(self.stride)?;
        if self.horizontal {
            if offset >= usize::from(plot.height) {
                return None;
            }
            plot.y += offset as u16;
            plot.height = (plot.height - offset as u16).min(self.thickness);
            plot.x += self.labels;
            plot.width -= self.labels;
            label.y = plot.y;
            label.height = 1;
            label.width = self.labels;
        } else {
            if offset >= usize::from(plot.width) {
                return None;
            }
            plot.x += offset as u16;
            plot.width = (plot.width - offset as u16).min(self.thickness);
            plot.height -= self.labels;
            label.x = plot.x;
            label.width = plot.width;
            label.y = plot.bottom();
            label.height = self.labels;
        }
        Some(Band {
            horizontal: self.horizontal,
            plot,
            label,
            thickness: self.thickness,
        })
    }
}

impl Band {
    pub(super) fn plot(self) -> Rect {
        self.plot
    }

    pub(super) fn is_label(self, point: Position) -> bool {
        self.label.contains(point)
    }

    pub(super) fn label(self, buf: &mut Buffer, line: &Line, style: Style) {
        if self.label.is_empty() {
            return;
        }
        let left = if self.horizontal {
            self.label.x
        } else {
            let used = line.width().min(usize::from(self.thickness)) as u16;
            self.label.x.saturating_add((self.thickness - used) / 2)
        };
        label(buf, line, style, left, self.label.y, self.label.right());
    }

    /// Split the requested width before clipping the final sub-bar.
    pub(super) fn member(mut self, index: usize, count: usize) -> Option<Self> {
        let step = (usize::from(self.thickness) / count.max(1)).max(1);
        let offset = index * step;
        let (x, size) = if self.horizontal {
            (&mut self.plot.y, &mut self.plot.height)
        } else {
            (&mut self.plot.x, &mut self.plot.width)
        };
        if offset >= usize::from(*size) {
            return None;
        }
        *x += offset as u16;
        *size = (*size - offset as u16).min(step as u16);
        Some(self)
    }

    /// Convert to the nearest eighth of a cell, including for u64::MAX.
    #[inline]
    pub(super) fn eighths(self, value: u64, ceiling: u64) -> u64 {
        let span = if self.horizontal {
            self.plot.width
        } else {
            self.plot.height
        };
        let clamped = u128::from(value.min(ceiling));
        ((clamped * (u128::from(span) * 8) + u128::from(ceiling) / 2) / u128::from(ceiling)) as u64
    }

    #[inline]
    pub(super) fn covers(self, point: Position, lo: u64, hi: u64) -> bool {
        if !self.plot.contains(point) {
            return false;
        }
        let distance = if self.horizontal {
            point.x - self.plot.x
        } else {
            self.plot.bottom() - 1 - point.y
        };
        (lo / 8..hi.div_ceil(8)).contains(&u64::from(distance))
    }

    #[inline]
    pub(super) fn paint(self, buf: &mut Buffer, lo: u64, hi: u64, style: Style) {
        let (start, end, rem) = ((lo / 8) as u16, (hi / 8) as u16, (hi % 8) as u16);
        if self.horizontal {
            horizontal(buf, self.plot, start, end, rem, style);
        } else {
            vertical(buf, self.plot, start, end, rem, style);
        }
    }
}

pub(super) fn chart_inner(area: Rect, block: Option<&crate::Block<'_>>) -> Rect {
    let mut rect = block.map_or(area, |block| block.inner(area));
    rect.width = rect.right() - rect.x;
    rect.height = rect.bottom() - rect.y;
    rect
}

#[cfg(test)]
mod tests;
