//! The borrowed, virtualized data-table path. See also [`crate::DataTable`]
//! for editable rows composed of styled lines.
//!
//! ```
//! use rstui_widgets::virtual_table::*;
//! use rstui_core::{Buffer,Rect,Widget};
//! struct Events;
//! impl CellSource for Events {
//!     fn row_count(&self) -> usize { 1_000_000 }
//!     fn cell(&self, row:usize, _:u64) -> CellValue<'_> {
//!         CellValue::Integer(row as i64)
//!     }
//! }
//! let model = TableModel::new(&Events, [Column::new(1, "Sequence", 12)])?;
//! let mut buf = Buffer::empty(Rect::new(0, 0, 400, 120));
//! VirtualTable::new(&Events, &model).offsets(800_000, 0).render(buf.area(), &mut buf);
//! # Ok::<(),DuplicateColumn>(())
//! ```

mod columns;
mod groups;
mod model;
mod source;

pub use columns::{Column, ColumnSetting, Columns, DuplicateColumn, Pin};
pub use groups::{Aggregate, GroupError, GroupHeader, GroupView, TableGroups};
pub use model::{CellKey, CellRange, TableModel};
pub use source::{CellSource, CellValue, Facets, Predicate, SortKey, TableQuery};

use crate::{AxisWindow, PageState, SortDirection};
use rstui_core::{Buffer, Color, Modifier, Position, Rect, Reveal, Style, VirtualAxis, Widget};

/// Pointer result in stable source IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableHit {
    /// Header label.
    Header(u64),
    /// Gap just after a column heading (drag to resize).
    Resize(u64),
    /// Visible body cell.
    Cell(CellKey),
}

/// Styles for the different states of a virtual table.
#[derive(Debug, Clone, Copy)]
pub struct TableStyle {
    /// Body style.
    pub body: Style,
    /// Fixed header.
    pub header: Style,
    /// Selected row.
    pub selected: Style,
    /// Selected cell rectangle.
    pub range: Style,
    /// Active cell within a selection.
    pub active: Style,
}
impl Default for TableStyle {
    fn default() -> Self {
        Self {
            body: Style::new(),
            header: Style::new().add_modifier(Modifier::BOLD),
            selected: Style::new().bg(Color::DarkGray),
            range: Style::new().bg(Color::Blue).fg(Color::White),
            active: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
}

/// A borrowed table that visits only visible cells on both axes.
/// The model's projection must be current. A mismatched revision renders
/// an empty body until [`TableModel::project`] runs.
#[derive(Clone, Copy)]
pub struct VirtualTable<'a> {
    source: &'a dyn CellSource,
    model: &'a TableModel,
    indicators: &'a [SortKey],
    top: usize,
    left: usize,
    start: usize,
    count: usize,
    pin: (usize, usize),
    style: TableStyle,
}

impl<'a> VirtualTable<'a> {
    /// Borrow a source and its prepared model.
    #[must_use]
    pub fn new(source: &'a dyn CellSource, model: &'a TableModel) -> Self {
        let count = if model.current(source) {
            model.len()
        } else {
            0
        };
        Self {
            source,
            model,
            indicators: model.sort(),
            top: 0,
            left: 0,
            start: 0,
            count,
            pin: (0, 0),
            style: TableStyle::default(),
        }
    }
    /// Set vertical row and horizontal cell offsets.
    #[must_use]
    pub fn offsets(mut self, top: usize, left: usize) -> Self {
        self.top = top;
        self.left = left;
        self
    }
    /// Show a local page after ordering and filtering. For remote pages
    /// present the fetched slice directly without calling this method.
    #[must_use]
    pub fn page(mut self, page: PageState) -> Self {
        let range = page.range(self.count);
        self.start = range.start;
        self.count = range.len();
        self
    }
    /// Keep rows at each edge, in addition to the header.
    #[must_use]
    pub fn pinned_rows(mut self, top: usize, bottom: usize) -> Self {
        self.pin = (top, bottom);
        self
    }
    /// Override header indicators for a server-ordered or grouped source.
    /// This affects only the heading. By default the model supplies the keys.
    #[must_use]
    pub fn sort_indicators(mut self, keys: &'a [SortKey]) -> Self {
        self.indicators = keys;
        self
    }

    /// Replace the default palette.
    #[must_use]
    pub fn style(mut self, style: TableStyle) -> Self {
        self.style = style;
        self
    }
    fn cols(&self, area: Rect) -> AxisWindow<'a> {
        let cols = &self.model.columns;
        AxisWindow::new(&cols.axis, self.left, usize::from(area.right() - area.x))
            .pinned(cols.left, cols.right)
    }
    fn rows<'b>(&self, axis: &'b VirtualAxis, area: Rect) -> AxisWindow<'b> {
        AxisWindow::new(
            axis,
            self.top,
            usize::from((area.bottom() - area.y).saturating_sub(1)),
        )
        .pinned(self.pin.0, self.pin.1)
    }
    /// Offsets that reveal the active cell without moving frozen regions.
    /// A hidden or off-page cell has no offsets.
    #[must_use]
    pub fn reveal(&self, area: Rect) -> Option<(usize, usize)> {
        let (row, col) = self.model.active()?;
        let axis = VirtualAxis::uniform(self.count, 1);
        Some((
            self.rows(&axis, area)
                .offset_for(row.checked_sub(self.start)?, Reveal::Nearest)?,
            self.cols(area).offset_for(col, Reveal::Nearest)?,
        ))
    }
    /// Resolve headers, resize handles and cells with the exact same clipped
    /// windows used for drawing.
    #[must_use]
    pub fn hit(&self, area: Rect, pos: Position) -> Option<TableHit> {
        if !area.contains(pos) {
            return None;
        }
        let cols = self.cols(area);
        let x = usize::from(pos.x - area.x);
        let ids = self.model.columns.visible_ids();
        if pos.y == area.y {
            return if let Some(i) = cols.hit(x) {
                Some(TableHit::Header(ids[i]))
            } else {
                Some(TableHit::Resize(ids[cols.hit(x.checked_sub(1)?)?]))
            };
        }
        let col = cols.hit(x)?;
        let axis = VirtualAxis::uniform(self.count, 1);
        let row = self
            .rows(&axis, area)
            .hit(usize::from(pos.y - area.y - 1))?;
        self.model
            .cell_at(self.source, self.start + row, col)
            .map(TableHit::Cell)
    }
}

fn label(buf: &mut Buffer, rect: Rect, text: &str, skip: usize, style: Style) {
    let row = buf.row_slice_mut(rect.y, rect.x..rect.right());
    for (cell, ch) in row.iter_mut().zip(text.chars().skip(skip)) {
        cell.symbol = if ch.is_control() { ' ' } else { ch };
        cell.apply_style(style);
    }
}

impl Widget for VirtualTable<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let x = usize::from(clip.x - area.x);
        let cols = self.cols(area).visible_in(x, x + usize::from(clip.width));
        let style = self.style;
        buf.set_style(clip, style.body);
        if area.y == clip.y {
            buf.set_style(Rect::new(clip.x, area.y, clip.width, 1), style.header);
            for col in cols.clone() {
                let Some(field) = self.model.columns.at(col.index) else {
                    continue;
                };
                let rect = Rect::new(area.x + col.offset as u16, area.y, col.visible as u16, 1);
                label(buf, rect, &field.label, col.skipped, style.header);
                if col.skipped + col.visible == col.size {
                    if let Some(sort) = self.indicators.iter().find(|k| k.column == field.id) {
                        let ch = if sort.direction == SortDirection::Ascending {
                            '↑'
                        } else {
                            '↓'
                        };
                        buf.set_cell(Position::new(rect.right() - 1, area.y), ch, style.header);
                    }
                }
            }
        }
        let axis = VirtualAxis::uniform(self.count, 1);
        let rows = self.rows(&axis, area);
        let from = usize::from((clip.y - area.y).saturating_sub(1));
        let to = usize::from((clip.bottom() - area.y).saturating_sub(1));
        let bounds = self.model.bounds();
        let active = self.model.active();
        for row in rows.visible_in(from, to) {
            let index = self.start + row.index;
            let Some(src) = self.model.source_row(index) else {
                continue;
            };
            let id = self.source.row_id(src);
            let y = area.y + 1 + row.offset as u16;
            if self.model.selected_rows().contains(&id) {
                buf.set_style(Rect::new(clip.x, y, clip.width, 1), style.selected);
            }
            for col in cols.clone() {
                let column = self.model.columns.visible_ids()[col.index];
                let rect = Rect::new(area.x + col.offset as u16, y, col.visible as u16, 1);
                let mut patch = self.source.style(src, column);
                if bounds
                    .as_ref()
                    .is_some_and(|(rr, cc)| rr.contains(&index) && cc.contains(&col.index))
                {
                    patch = patch.patch(style.range)
                }
                if active == Some((index, col.index)) {
                    patch = patch.patch(style.active)
                }
                buf.set_style(rect, patch);
                self.source
                    .cell(src, column)
                    .with_text(|s| label(buf, rect, s, col.skipped, Style::new()));
            }
        }
    }
}

/// Scrolling visibility and pinning menu in schema order. Use the returned
/// ID with [`Columns::show`], [`Columns::pin`] and [`Columns::move_to`].
pub struct ColumnMenu<'a> {
    columns: &'a Columns,
    offset: usize,
    focus: Option<usize>,
}
impl<'a> ColumnMenu<'a> {
    /// Show the complete schema, including hidden columns.
    #[must_use]
    pub fn new(columns: &'a Columns) -> Self {
        Self {
            columns,
            offset: 0,
            focus: None,
        }
    }
    /// First menu row and optional focused index in schema order.
    #[must_use]
    pub fn window(mut self, offset: usize, focus: Option<usize>) -> Self {
        self.offset = offset;
        self.focus = focus;
        self
    }
    /// Column ID at a mouse position.
    #[must_use]
    pub fn hit(&self, area: Rect, pos: Position) -> Option<u64> {
        if !area.contains(pos) {
            return None;
        }
        Some(
            self.columns
                .all()
                .get(self.offset.checked_add((pos.y - area.y) as usize)?)?
                .id,
        )
    }
}
impl Widget for ColumnMenu<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        for (y, (i, col)) in
            (area.y..area.bottom()).zip(self.columns.all().iter().enumerate().skip(self.offset))
        {
            let style = if Some(i) == self.focus {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                Style::new()
            };
            let check = if col.is_visible() { "[x] " } else { "[ ] " };
            let pin = match col.pin() {
                Pin::Start => "← ",
                Pin::None => "  ",
                Pin::End => "→ ",
            };
            crate::Paragraph::render_runs(
                [(check, style), (pin, style), (&col.label, style)].into_iter(),
                rstui_core::Alignment::Left,
                None,
                Rect::new(area.x, y, area.width, 1),
                buf,
            );
        }
    }
}

#[cfg(test)]
mod tests;
