//! Column bands and sparse merged cells in projected table coordinates.

use super::{CellKey, TableHit, VirtualTable, label};
use rstui_core::{Buffer, Position, Rect, Style, VirtualAxis};
use std::{fmt, ops::Range};

/// Two cells in the same layer must not claim the same position.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum SpanError {
    /// At least one dimension has no cells.
    Empty,
    /// A previously registered span owns part of this rectangle.
    Overlap,
}

impl fmt::Display for SpanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "a table span must contain at least one cell",
            Self::Overlap => "table spans overlap",
        })
    }
}
impl std::error::Error for SpanError {}

#[derive(Debug, Clone)]
pub(super) struct Span<'a> {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    text: &'a str,
    max_end: usize,
}

// Ordered by first row. Prefix maxima let a viewport skip completed
// intervals without allocating an entry per row in very tall spans.
#[derive(Default, Debug, Clone)]
pub(super) struct Spans<'a>(Vec<Span<'a>>);

impl<'a> Spans<'a> {
    fn insert(
        &mut self,
        rows: Range<usize>,
        columns: Range<usize>,
        text: &'a str,
    ) -> Result<(), SpanError> {
        if rows.is_empty() || columns.is_empty() {
            return Err(SpanError::Empty);
        }
        let start = self.0.partition_point(|s| s.max_end <= rows.start);
        let end = self.0.partition_point(|s| s.rows.start < rows.end);
        let candidates = &self.0[start..end];
        let candidates = Self::by_column(candidates, columns.start, columns.end);
        if candidates.iter().any(|s| {
            s.rows.end > rows.start
                && s.columns.start < columns.end
                && columns.start < s.columns.end
        }) {
            return Err(SpanError::Overlap);
        }
        let i = self
            .0
            .partition_point(|s| (s.rows.start, s.columns.start) < (rows.start, columns.start));
        let max_end = rows
            .end
            .max(i.checked_sub(1).map_or(0, |p| self.0[p].max_end));
        self.0.insert(
            i,
            Span {
                rows,
                columns,
                text,
                max_end,
            },
        );
        for next in &mut self.0[i + 1..] {
            if next.max_end >= max_end {
                break;
            }
            next.max_end = max_end;
        }
        Ok(())
    }
    fn by_column<'b>(items: &'b [Span<'a>], left: usize, right: usize) -> &'b [Span<'a>] {
        if items.len() > 1 && items[0].rows.start == items[items.len() - 1].rows.start {
            // A single header level or row of cells has disjoint columns.
            let from = items.partition_point(|s| s.columns.end <= left);
            let to = items.partition_point(|s| s.columns.start < right);
            &items[from..to]
        } else {
            items
        }
    }

    fn candidates(&self, row: usize) -> &[Span<'a>] {
        let i = self.0.partition_point(|s| s.max_end <= row);
        let j = self.0.partition_point(|s| s.rows.start <= row);
        &self.0[i..j]
    }

    pub(super) fn covering(&self, row: usize, column: usize) -> Option<&Span<'a>> {
        Self::by_column(self.candidates(row), column, column.saturating_add(1))
            .iter()
            .find(|s| s.rows.contains(&row) && s.columns.contains(&column))
    }

    pub(super) fn visible(
        &self,
        row: usize,
        segments: [(usize, usize); 3],
    ) -> impl Iterator<Item = &Span<'a>> {
        let items = self.candidates(row);
        let mut prior_end = 0;
        segments.into_iter().flat_map(move |(left, right)| {
            let previous = prior_end;
            prior_end = prior_end.max(right);
            Self::by_column(items, left, right).iter().filter(move |s| {
                s.rows.end > row
                    && left < right
                    && s.columns.start >= previous
                    && s.columns.start < right
                    && s.columns.end > left
            })
        })
    }

    fn levels(&self) -> u16 {
        self.0
            .last()
            .map_or(0, |s| s.max_end.min(u16::MAX.into()) as u16)
    }
}

/// Prepared spans in projected row and visible-column order. Ranges are
/// half-open. Rebuild after changing projection or order if spans should
/// follow particular records. Scrolling, resizing, pinning and paging
/// preserve their full-table coordinates.
///
/// ```
/// use rstui_widgets::TableLayout;
/// let mut layout = TableLayout::default();
/// layout.header(0, 0..3, "Shipping")?;
/// layout.merge(4..6, 1..3)?;
/// layout.footer(0, 0..2, "Total")?;
/// # Ok::<(),rstui_widgets::SpanError>(())
/// ```
#[derive(Debug, Default, Clone)]
pub struct TableLayout<'a> {
    headers: Spans<'a>,
    footers: Spans<'a>,
    pub(super) body: Spans<'a>,
}

impl<'a> TableLayout<'a> {
    /// Add a group above the leaf headings. Level zero is the top.
    pub fn header(
        &mut self,
        level: u16,
        columns: Range<usize>,
        text: &'a str,
    ) -> Result<(), SpanError> {
        let row = usize::from(level);
        self.headers.insert(row..row + 1, columns, text)
    }
    /// Add a footer below the scrolling body. Level zero is the first footer.
    pub fn footer(
        &mut self,
        level: u16,
        columns: Range<usize>,
        text: &'a str,
    ) -> Result<(), SpanError> {
        let row = usize::from(level);
        self.footers.insert(row..row + 1, columns, text)
    }
    /// The upper left cell supplies the value, style and hit target. Text
    /// separated by newlines occupies consecutive rows in the span.
    pub fn merge(&mut self, rows: Range<usize>, columns: Range<usize>) -> Result<(), SpanError> {
        self.body.insert(rows, columns, "")
    }
    /// Map any covered position to its owner in display coordinates.
    #[must_use]
    pub fn owner(&self, row: usize, column: usize) -> (usize, usize) {
        self.body
            .covering(row, column)
            .map_or((row, column), |span| (span.rows.start, span.columns.start))
    }
    /// Discard spans and retain the backing storage.
    pub fn clear(&mut self) {
        self.headers.0.clear();
        self.footers.0.clear();
        self.body.0.clear();
    }
}

/// Detailed pointer target, including optional bands and checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableTarget {
    /// A leaf header, resize handle or data cell.
    Data(TableHit),
    /// Header group level and first column ID.
    Header(u16, u64),
    /// Footer level and first column ID.
    Footer(u16, u64),
    /// Row checkbox by stable ID.
    Row(u64),
    /// Header checkbox for the configured selection scope.
    All,
}

impl<'a> VirtualTable<'a> {
    /// Attach header groups, footers and body spans.
    #[must_use]
    pub fn layout(mut self, layout: &'a TableLayout<'a>) -> Self {
        self.layout = Some(layout);
        self
    }

    // The inner area includes the leaf headers. Keep at least one
    // unambiguous header when the terminal is shorter than the bands.
    pub(super) fn inner(&self, area: Rect) -> Rect {
        let gutter = if self.gutter.is_some() {
            area.width.min(3)
        } else {
            0
        };
        let available = area.height.saturating_sub(1);
        let top = self.layout.map_or(0, |l| l.headers.levels()).min(available);
        let bottom = self
            .layout
            .map_or(0, |l| l.footers.levels())
            .min(available - top);
        Rect::new(
            area.x.saturating_add(gutter),
            area.y.saturating_add(top),
            area.width - gutter,
            area.height - top - bottom,
        )
    }

    fn band_at(&self, inner: Rect, area: Rect, y: u16) -> Option<(&Spans<'_>, u16, bool)> {
        let layout = self.layout?;
        if y < inner.y {
            Some((&layout.headers, y - area.y, true))
        } else if y >= inner.bottom() {
            Some((&layout.footers, y - inner.bottom(), false))
        } else {
            None
        }
    }

    /// Hit-test using exactly the same pinned segments as the renderer,
    /// including interior column gaps in merged cells.
    #[must_use]
    pub fn target(&self, area: Rect, pos: Position) -> Option<TableTarget> {
        if !area.contains(pos) {
            return None;
        }
        let inner = self.inner(area);
        let cols = self.cols(inner);
        let ids = self.model.columns.visible_ids();
        let x = pos.x.checked_sub(inner.x).map(usize::from);
        let spans_at = |span: &Span<'_>, x: usize| {
            cols.fragments(span.columns.clone())
                .any(|part| (part.offset..part.offset + part.visible).contains(&x))
        };
        if let Some((bands, level, header)) = self.band_at(inner, area, pos.y) {
            let x = x?;
            let span = bands
                .visible(level.into(), cols.intervals())
                .find(|s| spans_at(s, x))?;
            let id = *ids.get(span.columns.start)?;
            return Some(if header {
                TableTarget::Header(level, id)
            } else {
                TableTarget::Footer(level, id)
            });
        }
        if pos.y == inner.y {
            let Some(x) = x else {
                return Some(TableTarget::All);
            };
            let leaf = if let Some(i) = cols.hit(x) {
                TableHit::Header(ids[i])
            } else {
                // A gap within the trailing pinned band moves the column
                // to its right. When everything fits, all columns have
                // natural left-to-right positions regardless of pins.
                let columns = &self.model.columns;
                let right = columns.right != 0 && columns.axis.total() > usize::from(inner.width);
                let pinned = if right {
                    cols.hit(x + 1).filter(|&i| i >= ids.len() - columns.right)
                } else {
                    None
                };
                let i = pinned.or_else(|| cols.hit(x.checked_sub(1)?))?;
                TableHit::Resize(ids[i])
            };
            return Some(TableTarget::Data(leaf));
        }
        let axis = VirtualAxis::uniform(self.count, 1);
        let row = self.start
            + self
                .rows(&axis, inner)
                .hit(usize::from(pos.y - inner.y - 1))?;
        let Some(x) = x else {
            return Some(TableTarget::Row(
                self.source.row_id(self.model.source_row(row)?),
            ));
        };
        let owner = self.layout.and_then(|l| {
            l.body
                .visible(row, cols.intervals())
                .find(|s| spans_at(s, x))
        });
        let (row, column) = if let Some(s) = owner {
            (s.rows.start, s.columns.start)
        } else {
            (row, cols.hit(x)?)
        };
        Some(TableTarget::Data(TableHit::Cell(self.model.cell_at(
            self.source,
            row,
            column,
        )?)))
    }

    pub(super) fn paint_bands(&self, outer: Rect, inner: Rect, clip: Rect, buf: &mut Buffer) {
        if self.layout.is_none() {
            return;
        }
        let cols = self.cols(inner);
        for y in clip.y..clip.bottom() {
            let Some((bands, level, _)) = self.band_at(inner, outer, y) else {
                continue;
            };
            buf.set_style(Rect::new(clip.x, y, clip.width, 1), self.style.header);
            for span in bands.visible(level.into(), cols.intervals()) {
                for part in cols.fragments(span.columns.clone()) {
                    let rect = Rect::new(inner.x + part.offset as u16, y, part.visible as u16, 1);
                    let visible = rect.intersection(clip);
                    if !visible.is_empty() {
                        label(
                            buf,
                            visible,
                            span.text,
                            part.skipped + usize::from(visible.x - rect.x),
                            Style::new(),
                        );
                    }
                }
            }
        }
    }

    /// Return the stable owner of a displayed position, even outside the viewport.
    #[must_use]
    pub fn owner(&self, row: usize, column: usize) -> Option<CellKey> {
        if row >= self.model.len() || column >= self.model.columns.visible_ids().len() {
            return None;
        }
        let (row, column) = self.layout.map_or((row, column), |l| l.owner(row, column));
        self.model.cell_at(self.source, row, column)
    }
}

impl TableLayout<'_> {
    /// Move from the current owner by display rows and columns. For a
    /// positive step, count from the final cell in a merged rectangle.
    /// Landing inside another span resolves its owner before selection.
    pub fn step(
        &self,
        model: &mut super::TableModel,
        source: &dyn super::CellSource,
        rows: isize,
        columns: isize,
        extend: bool,
    ) -> bool {
        let Some((row, col)) = model.active() else {
            return model.select(source, 0, 0, false);
        };
        let span = self.body.covering(row, col);
        let shift = |i: usize, span: Option<&Range<usize>>, delta: isize, len: usize| {
            let base = span.map_or(i, |s| if delta > 0 { s.end - 1 } else { s.start });
            base.saturating_add_signed(delta).min(len.saturating_sub(1))
        };
        let dest_row = shift(row, span.map(|s| &s.rows), rows, model.len());
        let dest_col = shift(
            col,
            span.map(|s| &s.columns),
            columns,
            model.columns.visible_ids().len(),
        );
        let (row, col) = self.owner(dest_row, dest_col);
        model.select(source, row, col, extend)
    }
}
