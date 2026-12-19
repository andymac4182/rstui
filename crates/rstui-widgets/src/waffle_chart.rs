//! Proportional tiles with exact cumulative rounding and category hit tests.
//!
//! Use [`WaffleChart`] for shares of a whole. Its default 10 by 10 grid
//! assigns one tile per percentage point when space allows. It borrows
//! the same [`Slice`] data as [`crate::PieChart`].
use crate::Slice;
use rstui_core::{Buffer, Modifier, Position, Rect, Style, Widget};

#[derive(Debug, Clone, Copy)]
struct Grid {
    rect: Rect,
    cols: u16,
    rows: u16,
    hgap: u16,
    vgap: u16,
}
impl Grid {
    fn len(self) -> u32 {
        u32::from(self.cols) * u32::from(self.rows)
    }
    fn tile(self, index: u32) -> Rect {
        let col = index % u32::from(self.cols);
        let row = u32::from(self.rows) - 1 - index / u32::from(self.cols);
        let edge = |i: u32, size: u16, count: u16| (i * u32::from(size) / u32::from(count)) as u16;
        let r = self.rect;
        let x = edge(col, r.width, self.cols);
        let y = edge(row, r.height, self.rows);
        let w = edge(col + 1, r.width, self.cols) - x - self.hgap;
        let h = edge(row + 1, r.height, self.rows) - y - self.vgap;
        Rect::new(r.x + x, r.y + y, w, h)
    }
    fn index(self, p: Position) -> Option<u32> {
        let r = self.rect;
        if !r.contains(p) {
            return None;
        }
        let cell = |position: u16, count: u16, size: u16| {
            ((u32::from(position) + 1) * u32::from(count) - 1) / u32::from(size)
        };
        let col = cell(p.x - r.x, self.cols, r.width);
        let row = cell(p.y - r.y, self.rows, r.height);
        let i = (u32::from(self.rows) - 1 - row) * u32::from(self.cols) + col;
        self.tile(i).contains(p).then_some(i)
    }
}

// Round the cumulative fraction once. Even the largest possible slice
// of u64 values has a sum below 2^127, so doubling a remainder is safe.
fn tile_count(sum: u128, total: u128, count: u32) -> u32 {
    if total == 0 {
        return 0;
    }
    if let Some(n) = sum
        .checked_mul(u128::from(count))
        .and_then(|v| v.checked_add(total / 2))
    {
        return (n / total) as u32;
    }
    // A very large series can overflow the product. Divide as we
    // multiply so no rounding error can change a tile's owner.
    let (mut result, mut remainder) = (0u32, 0u128);
    for bit in (0..32).rev() {
        result *= 2;
        remainder *= 2;
        if remainder >= total {
            result += 1;
            remainder -= total;
        }
        if count & (1 << bit) != 0 {
            remainder += sum;
            if remainder >= total {
                result += 1;
                remainder -= total;
            }
        }
    }
    result + u32::from(remainder * 2 >= total)
}

/// Compare nonnegative values in a grid of equal units. Cells fill left to
/// right starting on the bottom row. Empty slices never receive a tile.
#[derive(Debug, Clone, Copy)]
pub struct WaffleChart<'a> {
    slices: &'a [Slice<'a>],
    cols: u16,
    rows: u16,
    gap: bool,
    symbols: &'a [char],
    selected: Option<usize>,
    emphasis: Style,
    base: Style,
}
impl<'a> WaffleChart<'a> {
    /// Borrow values, labels and colors.
    #[must_use]
    pub fn new(slices: &'a [Slice<'a>]) -> Self {
        Self {
            slices,
            cols: 10,
            rows: 10,
            gap: true,
            symbols: &[],
            selected: None,
            emphasis: Style::new().add_modifier(Modifier::REVERSED),
            base: Style::new(),
        }
    }
    /// Maximum grid dimensions. Each dimension shrinks to fit the viewport.
    /// A zero dimension disables the chart.
    #[must_use]
    pub fn grid(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols;
        self.rows = rows;
        self
    }
    /// Leave a separator cell when every tile has enough room.
    #[must_use]
    pub fn gaps(mut self, on: bool) -> Self {
        self.gap = on;
        self
    }
    /// Cycle through symbols for monochrome terminals. Empty uses solid blocks.
    #[must_use]
    pub fn symbols(mut self, symbols: &'a [char]) -> Self {
        self.symbols = symbols;
        self
    }
    /// Highlight the category at this index.
    #[must_use]
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }
    /// Set the base and selected styles.
    #[must_use]
    pub fn styles(mut self, base: Style, emphasis: Style) -> Self {
        self.base = base;
        self.emphasis = emphasis;
        self
    }
    fn layout(self, rect: Rect) -> Option<Grid> {
        let cols = self.cols.min(rect.width);
        let rows = self.rows.min(rect.height);
        if cols == 0 || rows == 0 {
            return None;
        }
        let hgap = u16::from(self.gap && rect.width / cols > 1);
        let vgap = u16::from(self.gap && rect.height / rows > 1);
        Some(Grid {
            rect,
            cols,
            rows,
            hgap,
            vgap,
        })
    }
    fn shares(&self, count: u32) -> impl Iterator<Item = (usize, std::ops::Range<u32>)> + '_ {
        let total = self
            .slices
            .iter()
            .map(|s| u128::from(s.value))
            .sum::<u128>();
        let mut sum = 0u128;
        let mut prev = 0;
        self.slices.iter().enumerate().map(move |(i, s)| {
            sum += u128::from(s.value);
            let end = tile_count(sum, total, count);
            let span = prev..end;
            prev = end;
            (i, span)
        })
    }
    /// Original category index of a visible tile. Separators, empty
    /// datasets and out-of-bounds positions have no target.
    #[must_use]
    pub fn hit_test(&self, area: Rect, p: Position) -> Option<usize> {
        let grid = self.layout(area)?;
        let tile = grid.index(p)?;
        self.shares(grid.len())
            .find(|(_, rows)| rows.contains(&tile))
            .map(|v| v.0)
    }
}

impl Widget for WaffleChart<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let Some(grid) = self.layout(area) else {
            return;
        };
        buf.set_style(area, self.base);
        for (i, span) in self.shares(grid.len()) {
            let style = self.base.fg(self.slices[i].color);
            let style = if self.selected == Some(i) {
                style.patch(self.emphasis)
            } else {
                style
            };
            let symbol = if self.symbols.is_empty() {
                '█'
            } else {
                self.symbols[i % self.symbols.len()]
            };
            for tile in span {
                buf.paint_region(grid.tile(tile), symbol, style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::Color;
    #[test]
    fn tiles_and_hit_testing_match_after_resizing_at_nonzero_origin() {
        let rows = [
            Slice::new(0, Color::Red, "None"),
            Slice::new(34, Color::Green, "A"),
            Slice::new(66, Color::Yellow, "B"),
        ];
        for w in 0..34 {
            for h in 0..22 {
                let r = Rect::new(3, 7, w, h);
                let mut buf = Buffer::empty(r);
                let widget = WaffleChart::new(&rows).symbols(&['X', 'A', 'B']);
                widget.render(r, &mut buf);
                for p in r.positions() {
                    let expected = match buf.get(p).unwrap().symbol {
                        ' ' => None,
                        'A' => Some(1),
                        'B' => Some(2),
                        _ => panic!(),
                    };
                    assert_eq!(widget.hit_test(r, p), expected);
                }
            }
        }
    }
    #[test]
    fn cumulative_rounding_handles_large_totals_without_losing_tiles() {
        let rows = [
            Slice::new(u64::MAX, Color::Red, "A"),
            Slice::new(u64::MAX, Color::Green, "B"),
            Slice::new(u64::MAX, Color::Blue, "C"),
        ];
        assert_eq!(tile_count(1 << 109, 1 << 110, u32::MAX), 1 << 31);
        let shares = WaffleChart::new(&rows).shares(100).collect::<Vec<_>>();
        assert_eq!(shares, [(0, 0..33), (1, 33..67), (2, 67..100)]);
        let none = [Slice::new(0, Color::Red, "None")];
        assert_eq!(
            WaffleChart::new(&none).hit_test(Rect::new(0, 0, 1, 1), Position::new(0, 0)),
            None
        );
    }
}
