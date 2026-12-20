//! [`Treemap`] — area-proportional tiling: every category becomes a coloured
//! rectangle whose **screen area** is proportional to its `u64` weight, the
//! dashboard primitive for "what makes up this whole" (disk by directory,
//! spend by team, errors by service, bundle size by module).
//!
//! # A pure projection, like every other widget
//!
//! `Treemap` owns no state. It is a list of caller-built [`TreemapTile`]s (a
//! label [`Line`], a `u64` weight, a [`Color`]); the reducer decides *what* the
//! tiles are (`du -s` totals it recomputes in `update`) and the widget only
//! projects them. That keeps it deterministically headless-testable and
//! composes with the Elm `view(&self)` model exactly like [`List`](crate::List)
//! and [`BarChart`](crate::BarChart).
//!
//! # The layout: a deterministic squarified tiling on integer cell rects
//!
//! A pie wedge is hard to read and a single bar hides the small slices, so a
//! treemap spends *both* screen dimensions: each tile's [`Rect`] area is its
//! share of the content rect. The split is the classic **squarified** rule —
//! greedily grow a row of tiles along the shorter side while the worst tile
//! aspect ratio keeps improving, fix that row, then recurse into the rectangle
//! that is left — so tiles stay close to square and a glance compares areas,
//! not slivers. It runs entirely on integer cell [`Rect`]s (the
//! [`Grid`](crate::Grid) tiling discipline): the running fractional remainder
//! is carried so cell rounding never loses or double-spends a column, and a
//! sub-cell strip is clamped away rather than recursed into (no zero-size
//! recursion, no divide-by-zero). Tiles are laid largest-first, so the order is
//! determined by the weights and the rectangle. Ties keep input order.
//!
//! # Total, never a panic
//!
//! Per the [`Gauge`](crate::Gauge) rule a pure projection is *total*: an empty
//! area, no tiles, an all-zero series (split evenly), a single tile, and far
//! more tiles than cells (the ones that round to nothing are simply dropped)
//! are all safe clips/no-ops — never a panic, never a divide-by-zero. An
//! optional framing [`Block`] follows the container-widget convention, and a
//! per-tile background plus a clipped label are stamped with the
//! [`BarChart`](crate::BarChart) clipped-`Line` pattern.

use crate::widget_data::Items;
use rstui_core::{Buffer, Color, Line, Position, Rect, Style, Widget};

use crate::{bar_fill, block::Block};

/// One category of a [`Treemap`]: a label [`Line`], its `u64` weight, and the
/// background [`Color`] its tile is filled with.
///
/// Build the label from anything a [`Line`] is built from (`&str`, `String`,
/// [`Span`](rstui_core::Span), [`Line`], `Vec<Span>`); style its text through
/// the [`Line`] it wraps (the tile *background* is `color`, the
/// [`label_style`](Treemap::label_style) and per-span styles layer on top).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TreemapTile<'a> {
    /// The clipped caption stamped inside the tile.
    label: Line<'a>,
    /// The weight whose share of the content rect this tile's area is.
    value: u64,
    /// The tile's background fill colour.
    color: Color,
}

impl<'a> TreemapTile<'a> {
    /// A tile of weight `value`, background `color`, captioned `label`
    /// (anything convertible to a [`Line`]).
    pub fn new(value: u64, color: Color, label: impl Into<Line<'a>>) -> Self {
        Self {
            label: label.into(),
            value,
            color,
        }
    }
}

/// An area-proportional tiling of caller-built [`TreemapTile`]s with an
/// optional framing [`Block`].
///
/// Each tile's [`Rect`] area is its share of the content rect, placed by a
/// deterministic squarified split (worst-aspect-ratio greedy rows, recursing
/// into the leftover rectangle, largest weight first). Every tile is filled
/// with its [`TreemapTile`] colour, an optional [`padding`](Self::padding) gap
/// is left between tiles, and the label is stamped clipped inside the tile with
/// a base [`Style`] (filling the content) cascading into
/// [`label_style`](Self::label_style) then the label's own
/// [`Line`]/[`Span`](rstui_core::Span) styles.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Color, Position, Rect, Widget};
/// use rstui_widgets::{Treemap, TreemapTile};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
/// Treemap::new([
///     TreemapTile::new(3, Color::Red, "a"),
///     TreemapTile::new(1, Color::Blue, "b"),
/// ])
/// .render(buf.area(), &mut buf);
///
/// // The 3:1 split fills the whole 4x2 rect with the two tile colours.
/// assert_eq!(buf.get(Position::new(0, 0)).unwrap().bg, Color::Red);
/// assert_eq!(buf.get(Position::new(3, 0)).unwrap().bg, Color::Blue);
/// ```
#[derive(Debug, Default, Clone)]
pub struct Treemap<'a> {
    tiles: Items<'a, TreemapTile<'a>>,
    padding: u16,
    block: Option<Block<'a>>,
    style: Style,
    label_style: Style,
}

impl<'a> Treemap<'a> {
    /// A treemap of `tiles`, gapless, with no frame.
    pub fn new<I>(tiles: I) -> Self
    where
        I: IntoIterator<Item = TreemapTile<'a>>,
    {
        Self {
            tiles: Items::Owned(tiles.into_iter().collect()),
            ..Self::default()
        }
    }

    /// Borrow prepared tiles without collecting or cloning them on each draw.
    #[must_use]
    pub fn from_slice(tiles: &'a [TreemapTile<'a>]) -> Self {
        Self {
            tiles: Items::Borrowed(tiles),
            ..Self::default()
        }
    }

    /// Sets the blank gap left on each inner side between adjacent tiles
    /// (default `0`). A tile shrunk to nothing by the gap is dropped, never a
    /// panic.
    #[must_use]
    pub fn padding(mut self, padding: u16) -> Self {
        self.padding = padding;
        self
    }

    /// Frames the map in `block`; tiles render into [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`]; it also fills the content area so a background
    /// covers any cell no tile reaches.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Sets the base [`Style`] for labels, beneath each label's own
    /// [`Line`]/[`Span`](rstui_core::Span) styles and over the tile colour.
    #[must_use]
    pub fn label_style(mut self, style: Style) -> Self {
        self.label_style = style;
        self
    }
}

/// A tile resolved to an integer cell [`Rect`]; the layout's output unit.
#[derive(Debug, Default, Clone, Copy)]
struct Placed {
    rect: Rect,
    idx: usize,
}

/// The weight share of one input tile, kept paired with its original index so
/// the colour/label survive the largest-first sort.
#[derive(Debug, Default, Clone, Copy)]
struct Weighted {
    value: f64,
    idx: usize,
}

/// The worst (largest) aspect ratio in a row of `areas` laid along a strip of
/// squared side length `side2`, given the row's running area `sum` (Bruls et al.). Never
/// divides by zero — an empty row or a zero side is "infinitely bad".
fn worst_ratio(lo: f64, hi: f64, sum: f64, side2: f64) -> f64 {
    if side2 <= 0.0 || sum <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = sum * sum;
    (side2 * hi / s2).max(s2 / (side2 * lo))
}

/// Squarified layout: places `weights` (already largest-first, all `> 0`) into
/// `area`, visiting one [`Placed`] per tile that rounds to a non-empty rect.
///
/// Iterative worklist over (sub-rect, weight-range, remaining-area) so a deep
/// recursion can never blow the stack; integer cell rects with a carried
/// fractional remainder so rounding neither loses nor double-spends a cell.
fn squarify(weights: &[Weighted], area: Rect, mut place: impl FnMut(Placed)) {
    // (start, end) into `weights`, the rect that range tiles, and the data-area
    // sum still to place inside it.

    let total: f64 = weights.iter().map(|w| w.value).sum();
    if total <= 0.0 || area.width == 0 || area.height == 0 {
        return;
    }
    let mut work = Some((0, weights.len(), area, total));

    while let Some((start, end, rect, remaining)) = work.take() {
        if start >= end || rect.width == 0 || rect.height == 0 || remaining <= 0.0 {
            continue;
        }
        // Lay the next row along the shorter side so tiles trend square.
        let horizontal = rect.width <= rect.height;
        // Convert squared side length from cells to weight units.
        // Using cell lengths directly makes unit changes alter the layout.
        let short = f64::from(rect.width.min(rect.height));
        let long = f64::from(rect.width.max(rect.height));
        let side2 = remaining * short / long;
        // Grow the row while the worst aspect ratio keeps improving.
        let mut row_end = start + 1;
        let mut row_sum = weights[start].value;
        // Sorted descending. The endpoints give both extrema in O(1).
        let largest = weights[start].value;
        while row_end < end {
            let next = weights[row_end].value;
            let cur = worst_ratio(weights[row_end - 1].value, largest, row_sum, side2);
            let with = worst_ratio(next, largest, row_sum + next, side2);
            if with > cur {
                break;
            }
            row_sum += next;
            row_end += 1;
        }

        // The fraction of the still-remaining data area this row consumes maps
        // to its thickness across the long axis (integer cells).
        let frac = (row_sum / remaining).clamp(0.0, 1.0);
        let (placed_rect, rest_rect) = if horizontal {
            let band_h = (frac * f64::from(rect.height)).round() as u16;
            let band_h = band_h.min(rect.height).max(1);
            (
                Rect::new(rect.x, rect.y, rect.width, band_h),
                Rect::new(
                    rect.x,
                    rect.y.saturating_add(band_h),
                    rect.width,
                    rect.height.saturating_sub(band_h),
                ),
            )
        } else {
            let band_w = (frac * f64::from(rect.width)).round() as u16;
            let band_w = band_w.min(rect.width).max(1);
            (
                Rect::new(rect.x, rect.y, band_w, rect.height),
                Rect::new(
                    rect.x.saturating_add(band_w),
                    rect.y,
                    rect.width.saturating_sub(band_w),
                    rect.height,
                ),
            )
        };

        // Slice the row band proportionally along its long axis, carrying the
        // fractional remainder so the cells exactly fill the band.
        if horizontal {
            let mut x = placed_rect.x;
            let mut acc = 0.0_f64;
            let mut used = 0u16;
            for (k, w) in weights[start..row_end].iter().enumerate() {
                let last = k + 1 == row_end - start;
                acc += w.value / row_sum * f64::from(placed_rect.width);
                let w_cells = if last {
                    placed_rect.width.saturating_sub(used)
                } else {
                    (acc.round() as u16).saturating_sub(used)
                };
                if w_cells > 0 {
                    place(Placed {
                        rect: Rect::new(x, placed_rect.y, w_cells, placed_rect.height),
                        idx: w.idx,
                    });
                    x = x.saturating_add(w_cells);
                    used = used.saturating_add(w_cells);
                }
            }
        } else {
            let mut y = placed_rect.y;
            let mut acc = 0.0_f64;
            let mut used = 0u16;
            for (k, w) in weights[start..row_end].iter().enumerate() {
                let last = k + 1 == row_end - start;
                acc += w.value / row_sum * f64::from(placed_rect.height);
                let h_cells = if last {
                    placed_rect.height.saturating_sub(used)
                } else {
                    (acc.round() as u16).saturating_sub(used)
                };
                if h_cells > 0 {
                    place(Placed {
                        rect: Rect::new(placed_rect.x, y, placed_rect.width, h_cells),
                        idx: w.idx,
                    });
                    y = y.saturating_add(h_cells);
                    used = used.saturating_add(h_cells);
                }
            }
        }

        // Recurse into what is left with the rest of the weights.
        if row_end < end {
            work = Some((row_end, end, rest_rect, remaining - row_sum));
        }
    }
}

impl Treemap<'_> {
    fn visit(&self, inner: Rect, mut emit: impl FnMut(usize, Rect, bool)) {
        if inner.is_empty() || self.tiles.is_empty() {
            return;
        }
        // A zero weight gets no cells unless every weight is zero, in
        // which case all tiles have the same share. Compare the original
        // integers for ordering, even when they exceed f64 precision.
        let max = self.tiles.iter().map(|t| t.value).max().unwrap_or(0);
        let mut weights: crate::scratch::Scratch<Weighted> = self
            .tiles
            .iter()
            .enumerate()
            .map(|(idx, tile)| Weighted {
                idx,
                value: if max == 0 {
                    1.0
                } else {
                    tile.value as f64 / max as f64
                },
            })
            .collect();
        weights.sort_unstable_by_key(|t| (std::cmp::Reverse(self.tiles[t.idx].value), t.idx));
        let n = weights.partition_point(|w| w.value > 0.0);
        let pad = self.padding;
        let both = pad.saturating_mul(2);
        squarify(&weights[..n], inner, |piece| {
            let r = piece.rect;
            if r.width <= both || r.height <= both {
                // Keep narrow slivers solid, without a caption.
                emit(piece.idx, r, false);
            } else {
                emit(
                    piece.idx,
                    Rect::new(r.x + pad, r.y + pad, r.width - both, r.height - both),
                    true,
                );
            }
        });
    }

    /// Input tile at this point, including its caption. Padding between
    /// tiles and the outer frame have no target.
    #[must_use]
    pub fn hit_test(&self, area: Rect, point: Position) -> Option<usize> {
        let inner = crate::chart_math::inner(area, self.block.as_ref());
        if !inner.contains(point) {
            return None;
        }
        let mut hit = None;
        self.visit(inner, |index, rect, _| {
            if rect.contains(point) {
                hit = Some(index);
            }
        });
        hit
    }
}

impl Widget for Treemap<'_> {
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let inner = crate::chart_math::inner(area, self.block.as_ref());
        if let Some(block) = self.block.take() {
            block.render(area, buf);
        }
        if inner.intersection(buf.area()).is_empty() {
            return;
        }
        buf.set_style(inner, self.style);
        let labels = self.style.patch(self.label_style);
        self.visit(inner, |index, rect, caption| {
            let tile = &self.tiles[index];
            buf.set_style(rect, Style::new().bg(tile.color));
            if caption {
                bar_fill::label(
                    buf,
                    &tile.label,
                    labels.bg(tile.color),
                    rect.x,
                    rect.y,
                    rect.right(),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Modifier, Span};

    /// Renders `widget` into a fresh `width`×`height` buffer and returns the
    /// glyphs as one newline-terminated line per row (the bar_chart helper).
    fn lines<W: Widget>(widget: W, width: u16, height: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push(buf.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    /// The background colour at every cell, one newline-terminated row of
    /// single-letter colour codes, for area-proportion snapshots.
    fn bg_grid<W: Widget>(widget: W, width: u16, height: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push(match buf.get(Position::new(x, y)).unwrap().bg {
                    Color::Red => 'R',
                    Color::Blue => 'B',
                    Color::Green => 'G',
                    Color::Yellow => 'Y',
                    Color::Reset => '.',
                    _ => '?',
                });
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn two_tiles_split_proportional_to_their_weights() {
        // 3:1 over a 4x2 (8 cells) → Red ~6 cells, Blue ~2.
        let map = Treemap::new([
            TreemapTile::new(3, Color::Red, ""),
            TreemapTile::new(1, Color::Blue, ""),
        ]);
        assert_eq!(bg_grid(map, 4, 2), "RRRB\nRRRB\n");
    }

    #[test]
    fn a_single_tile_fills_the_whole_area() {
        let map = Treemap::new([TreemapTile::new(1, Color::Green, "x")]);
        assert_eq!(bg_grid(map, 3, 2), "GGG\nGGG\n");
        // The label is stamped at the tile's top-left.
        assert_eq!(
            lines(Treemap::new([TreemapTile::new(1, Color::Green, "x")]), 3, 2),
            "x  \n   \n"
        );
    }

    #[test]
    fn the_label_is_clipped_to_its_tile() {
        // "longlabel" cannot fit a 2-wide tile; it is clipped, never overflows.
        let map = Treemap::new([
            TreemapTile::new(1, Color::Red, "longlabel"),
            TreemapTile::new(1, Color::Blue, "y"),
        ]);
        // 1:1 over 4x1 → two 2-wide tiles; "lo" then "y".
        assert_eq!(lines(map, 4, 1), "loy \n");
    }

    #[test]
    fn an_all_zero_series_tiles_evenly_not_blank() {
        // Every weight 0 → equal share, the map is never blank.
        let map = Treemap::new([
            TreemapTile::new(0, Color::Red, ""),
            TreemapTile::new(0, Color::Blue, ""),
        ]);
        assert_eq!(bg_grid(map, 4, 1), "RRBB\n");
    }

    #[test]
    fn far_more_tiles_than_cells_drop_the_ones_that_round_away() {
        // 6 equal tiles into 2 cells: only the cells that exist are filled,
        // every cell is some tile's colour, nothing panics.
        let map = Treemap::new([
            TreemapTile::new(1, Color::Red, ""),
            TreemapTile::new(1, Color::Blue, ""),
            TreemapTile::new(1, Color::Green, ""),
            TreemapTile::new(1, Color::Yellow, ""),
            TreemapTile::new(1, Color::Red, ""),
            TreemapTile::new(1, Color::Blue, ""),
        ]);
        let g = bg_grid(map, 2, 1);
        assert_eq!(g.len(), 3); // "??\n"
        assert!(!g.contains('.'), "every cell is covered by some tile");
    }

    #[test]
    fn padding_insets_each_tile_leaving_the_base_between() {
        // One tile, padding 1, over 4x3 → a 2x1 body inset by one cell.
        let map = Treemap::new([TreemapTile::new(1, Color::Red, "")]).padding(1);
        assert_eq!(bg_grid(map, 4, 3), "....\n.RR.\n....\n");
    }

    #[test]
    fn a_block_frames_the_map_in_the_inner_area() {
        let map = Treemap::new([TreemapTile::new(1, Color::Red, "")]).block(Block::bordered());
        assert_eq!(lines(map, 3, 3), "┌─┐\n│ │\n└─┘\n");
        assert_eq!(
            bg_grid(
                Treemap::new([TreemapTile::new(1, Color::Red, "")]).block(Block::bordered()),
                3,
                3
            ),
            "...\n.R.\n...\n"
        );
    }

    #[test]
    fn no_tiles_with_a_block_still_renders_the_block() {
        let map = Treemap::new(Vec::<TreemapTile>::new()).block(Block::bordered());
        assert_eq!(lines(map, 3, 3), "┌─┐\n│ │\n└─┘\n");
    }

    #[test]
    fn style_cascades_base_then_label_style_then_span() {
        let tile = TreemapTile::new(
            1,
            Color::Blue,
            Line::from(Span::styled("L", Style::new().fg(Color::Red))),
        );
        let map = Treemap::new([tile])
            .style(Style::new().bg(Color::Green))
            .label_style(Style::new().add_modifier(Modifier::BOLD));
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
        map.render(buf.area(), &mut buf);

        let l = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(l.symbol, 'L');
        assert_eq!(l.fg, Color::Red); // span fg wins
        assert!(l.modifier.contains(Modifier::BOLD)); // label_style cascades
        assert_eq!(l.bg, Color::Blue); // tile colour over the base fill
    }

    #[test]
    fn a_tiny_area_clips_without_a_panic() {
        let map = Treemap::new([
            TreemapTile::new(5, Color::Red, "a"),
            TreemapTile::new(2, Color::Blue, "b"),
        ]);
        // 1x1: a single cell, the largest tile wins it, no divide-by-zero.
        assert_eq!(bg_grid(map, 1, 1), "R\n");
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        Treemap::new([TreemapTile::new(5, Color::Red, "x")])
            .render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(
            buf.cells()
                .iter()
                .all(|c| c.symbol == ' ' && c.bg == Color::Reset)
        );
    }

    #[test]
    fn a_block_too_small_for_an_inner_area_draws_no_tiles() {
        let map = Treemap::new([TreemapTile::new(1, Color::Red, "x")]).block(Block::bordered());
        assert_eq!(lines(map, 2, 2), "┌┐\n└┘\n");
    }

    #[test]
    fn tile_geometry_depends_on_proportions_not_the_weight_unit() {
        let tiles = |scale| {
            [4u64, 1, 5, 2, 7, 3, 0]
                .map(|v| TreemapTile::new(v * scale, Color::Indexed(v as u8), "x"))
        };
        let small = tiles(1u64);
        let large = tiles(1_000_000_000);
        for (w, h) in [(1, 1), (14, 5), (8, 18), (40, 16), (28, 22)] {
            let rect = Rect::new(7, 5, w, h);
            for padding in [0, 1, 3, u16::MAX] {
                let chart = Treemap::from_slice(&small).padding(padding);
                let mut a = Buffer::empty(rect);
                let mut b = Buffer::empty(rect);
                chart.clone().render(rect, &mut a);
                Treemap::from_slice(&large)
                    .padding(padding)
                    .render(rect, &mut b);
                for p in rect.positions() {
                    let tile = a.get(p).unwrap();
                    assert_eq!(b.get(p), Some(tile), "padding {padding}, {rect:?}, {p:?}");
                    let input = small.iter().position(|t| t.color == tile.bg);
                    assert_eq!(chart.hit_test(rect, p), input);
                    assert_ne!(tile.bg, Color::Indexed(0));
                    if padding == 0 {
                        assert!(input.is_some());
                    }
                }
            }
        }
    }
}
