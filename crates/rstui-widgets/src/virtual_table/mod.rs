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
mod controls;
pub use controls::{FilterBar, FilterHit, TableControls};
mod edit;
pub use edit::{
    CellEdit, CellEdits, EditError, EditableCells, PasteError, TableEditor, TablePaste,
};
mod facets;
mod groups;
pub use facets::{FacetIndex, FacetMenu, FacetSelection, FacetValue, FilterStyle};
mod model;
mod paint;
mod source;
mod spans;
mod tree;
pub use spans::{SpanError, TableLayout, TableTarget};
pub use tree::{RowLink, RowOutline, TableTree, TreeError, TreeMarker, TreeRows, TreeSource};

pub use columns::{Column, ColumnSetting, Columns, DuplicateColumn, Pin};
pub use groups::{Aggregate, GroupError, GroupHeader, GroupView, TableGroups};
pub use model::{CellKey, CellRange, RowRanges, RowScope, TableModel};
pub use source::{
    CellSource, CellValue, Facets, Predicate, SearchMode, SortKey, TableQuery, fuzzy_rank,
};

use crate::{AxisWindow, CheckState, PageState, SortDirection};
use rstui_core::{Buffer, Color, Modifier, Position, Rect, Reveal, Style, VirtualAxis, Widget};

/// Pointer result in stable source IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableHit {
    /// Header label.
    Header(u64),
    /// Resize gap after a heading, or before a column fixed to the
    /// right edge while the table overflows.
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
    resize_handles: Option<Style>,
    layout: Option<&'a TableLayout<'a>>,
    gutter: Option<CheckState>,
    checks: Option<&'a [std::ops::Range<usize>]>,
    tree_column: Option<u64>,
    editor: Option<(CellKey, &'a rstui_core::TextEdit)>,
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
            resize_handles: None,
            layout: None,
            gutter: None,
            checks: None,
            tree_column: None,
            editor: None,
        }
    }
    /// Indent records and draw the source's disclosure marker in this
    /// column. Merged cells and the active text editor retain their full width.
    #[must_use]
    pub fn tree_column(mut self, id: u64) -> Self {
        self.tree_column = Some(id);
        self
    }

    /// Use compact source ranges for row highlighting and checks in
    /// place of the model's selected IDs. Stale ranges show no checks.
    /// To include a checkbox gutter, pass [`RowRanges::row_check`] to
    /// [`Self::gutter`].
    #[must_use]
    pub fn row_ranges(mut self, rows: &'a RowRanges) -> Self {
        self.checks = Some(if rows.current(self.source) {
            rows.ranges()
        } else {
            &[]
        });
        self
    }

    /// Show a pinned checkbox gutter. Compute the header marker once
    /// in update with [`TableModel::row_check`] for the desired scope.
    #[must_use]
    pub fn gutter(mut self, check: CheckState) -> Self {
        self.gutter = Some(check);
        self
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
    /// Inspect the page start and the same row and column windows used
    /// by hit testing and drawing. These exclude headers, footers and the
    /// checkbox gutter. Add the page start to row indices before asking
    /// [`TableModel::source_row`] for their source positions.
    pub fn with_windows<R>(
        &self,
        area: Rect,
        inspect: impl FnOnce(usize, AxisWindow<'_>, AxisWindow<'_>) -> R,
    ) -> R {
        let inner = self.inner(area);
        let axis = VirtualAxis::uniform(self.count, 1);
        inspect(self.start, self.rows(&axis, inner), self.cols(inner))
    }

    /// Offsets that reveal the active cell without moving frozen regions.
    /// A hidden or off-page cell has no offsets.
    #[must_use]
    pub fn reveal(&self, area: Rect) -> Option<(usize, usize)> {
        let area = self.inner(area);
        let (row, col) = self.model.active()?;
        let axis = VirtualAxis::uniform(self.count, 1);
        Some((
            self.rows(&axis, area)
                .offset_for(row.checked_sub(self.start)?, Reveal::Nearest)?,
            self.cols(area).offset_for(col, Reveal::Nearest)?,
        ))
    }
    /// Mark draggable header gaps with a vertical line. Only column
    /// boundaries that resolve to [`TableHit::Resize`] receive a handle.
    /// By default gaps are left blank.
    #[must_use]
    pub fn resize_handles(mut self, style: Style) -> Self {
        self.resize_handles = Some(style);
        self
    }

    /// Capture the stable column ID and width for a visible resize
    /// handle. Pass [`crate::ResizeDrag::size_at`] to [`Columns::resize`]
    /// on motion and release. The column's width limits apply.
    #[must_use]
    pub fn column_resize_at(&self, area: Rect, pos: Position) -> Option<(u64, crate::ResizeDrag)> {
        let TableHit::Resize(id) = self.hit(area, pos)? else {
            return None;
        };
        Some((
            id,
            self.model.columns.drag(id, pos, self.inner(area).width)?,
        ))
    }

    /// Resolve headers, resize handles and cells with the exact same clipped
    /// windows used for drawing.
    #[must_use]
    pub fn hit(&self, area: Rect, pos: Position) -> Option<TableHit> {
        match self.target(area, pos)? {
            TableTarget::Data(hit) => Some(hit),
            _ => None,
        }
    }
}

fn label(buf: &mut Buffer, rect: Rect, text: &str, skip: usize, style: Style) {
    let row = buf.row_slice_mut(rect.y, rect.x..rect.right());
    for (cell, ch) in row.iter_mut().zip(text.chars().skip(skip)) {
        cell.symbol = if ch.is_control() { ' ' } else { ch };
        cell.apply_style(style);
    }
}

fn checkbox(buf: &mut Buffer, outer: Rect, clip: Rect, y: u16, check: CheckState, style: Style) {
    let cells = Rect::new(outer.x, y, outer.width.min(3), 1).intersection(clip);
    if cells.is_empty() {
        return;
    }
    let mark = match check {
        CheckState::Checked => "[x]",
        CheckState::Mixed => "[-]",
        CheckState::Unchecked => "[ ]",
    };
    label(buf, cells, mark, (cells.x - outer.x) as usize, style);
}

impl Widget for VirtualTable<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let outer = area;
        let area = self.inner(outer);
        let x = usize::from(clip.x.saturating_sub(area.x));
        let cols = self
            .cols(area)
            .visible_in(x, usize::from(clip.right().saturating_sub(area.x)));
        let style = self.style;
        buf.set_style(clip, style.body);
        self.paint_bands(outer, area, clip, buf);
        if clip.y <= area.y && area.y < clip.bottom() {
            buf.set_style(Rect::new(clip.x, area.y, clip.width, 1), style.header);
            if let Some(check) = self.gutter {
                checkbox(buf, outer, clip, area.y, check, style.header);
            }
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
            if let Some(style) = self.resize_handles {
                // Include a one-cell halo for boundaries just inside a
                // clipped header, even when the label itself is offscreen.
                let columns = &self.model.columns;
                let end = columns.visible_ids().len() - columns.right;
                let overflow = columns.axis.total() > usize::from(area.width);
                let upto = usize::from(clip.right().saturating_sub(area.x)) + 1;
                for col in self.cols(area).visible_in(x.saturating_sub(1), upto) {
                    let gap = if overflow && col.index >= end {
                        let Some(before) = col.offset.checked_sub(1) else {
                            continue;
                        };
                        before
                    } else {
                        col.offset + col.visible
                    };
                    if gap < usize::from(area.width) {
                        let pos = Position::new(area.x + gap as u16, area.y);
                        if clip.contains(pos)
                            && self.hit(outer, pos)
                                == Some(TableHit::Resize(columns.visible_ids()[col.index]))
                        {
                            buf.set_cell(pos, '│', style);
                        }
                    }
                }
            }
        }
        let axis = VirtualAxis::uniform(self.count, 1);
        let rows = self.rows(&axis, area);
        let from = usize::from(clip.y.saturating_sub(area.y).saturating_sub(1));
        let to = usize::from(clip.bottom().saturating_sub(area.y).saturating_sub(1));
        let spans = self
            .layout
            .map(|layout| (&layout.body, self.cols(area).intervals()));
        // Store common screen widths on the stack. Wider grids use
        // the same streaming path as rows with custom overlays.
        let mut runs = [paint::ColumnRun::default(); 256];
        let mut n = 0;
        for col in cols.clone() {
            if n == runs.len() {
                n = 0;
                break;
            }
            runs[n] = paint::ColumnRun {
                index: col.index,
                id: self.model.columns.visible_ids()[col.index],
                start: area.x + col.offset as u16 - clip.x,
                width: col.visible as u16,
                skip: col.skipped as u16,
            };
            n += 1;
        }
        let runs = &runs[..n];
        let bounds = self.model.bounds();
        let active = self.model.active();
        for row in rows.visible_in(from, to) {
            let index = self.start + row.index;
            let Some(src) = self.model.source_row(index) else {
                continue;
            };
            let id = self.source.row_id(src);
            let y = area.y + 1 + row.offset as u16;
            let selected = match self.checks {
                Some(runs) => RowRanges::in_runs(runs, src),
                None => self.model.selected_rows().contains(&id),
            };
            if selected {
                buf.set_style(Rect::new(clip.x, y, clip.width, 1), style.selected);
            }
            if self.gutter.is_some() {
                checkbox(
                    buf,
                    outer,
                    clip,
                    y,
                    if selected {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    },
                    Style::new(),
                );
            }
            let mut merged = false;
            if let Some((spans, segments)) = spans {
                for span in spans.visible(index, segments) {
                    merged = true;
                    let owner = (span.rows.start, span.columns.start);
                    let Some(source_row) = self.model.source_row(owner.0) else {
                        continue;
                    };
                    let Some(&column) = self.model.columns.visible_ids().get(owner.1) else {
                        continue;
                    };
                    let draft = self.editor.filter(|(key, _)| {
                        key.column == column && key.row == self.source.row_id(source_row)
                    });
                    let mut show_editor = index == owner.0;
                    for part in self.cols(area).fragments(span.columns.clone()) {
                        let full =
                            Rect::new(area.x + part.offset as u16, y, part.visible as u16, 1);
                        let rect = full.intersection(clip);
                        if rect.is_empty() {
                            continue;
                        }
                        let mut patch = self.source.style(source_row, column);
                        if bounds.as_ref().is_some_and(|(rr, cc)| {
                            *rr.start() < span.rows.end
                                && owner.0 <= *rr.end()
                                && *cc.start() < span.columns.end
                                && owner.1 <= *cc.end()
                        }) {
                            patch = patch.patch(style.range);
                        }
                        if active.is_some_and(|(r, c)| {
                            span.rows.contains(&r) && span.columns.contains(&c)
                        }) {
                            patch = patch.patch(style.active);
                        }
                        buf.set_style(rect, patch);
                        if let Some((_, edit)) = draft {
                            if show_editor {
                                crate::Input::new(edit).focused(true).render(rect, buf);
                                show_editor = false;
                            }
                            continue;
                        }
                        self.source.cell(source_row, column).with_text(|text| {
                            if let Some(line) = text.split('\n').nth(index - owner.0) {
                                label(
                                    buf,
                                    rect,
                                    line,
                                    part.skipped + usize::from(rect.x - full.x),
                                    Style::new(),
                                );
                            }
                        });
                    }
                }
            }
            let row = paint::Row {
                source: self.source,
                row: src,
                selected: bounds
                    .as_ref()
                    .and_then(|(rr, cc)| rr.contains(&index).then_some(cc)),
                active: active.and_then(|(r, c)| (r == index).then_some(c)),
                style,
            };
            if !merged
                && self.tree_column.is_none()
                && self.editor.is_none_or(|(key, _)| key.row != id)
                && !runs.is_empty()
            {
                row.paint(buf.row_slice_mut(y, clip.x..clip.right()), runs);
                continue;
            }
            for col in cols.clone() {
                if merged
                    && spans.is_some_and(|(spans, _)| spans.covering(index, col.index).is_some())
                {
                    continue;
                }
                let column = self.model.columns.visible_ids()[col.index];
                let rect = Rect::new(area.x + col.offset as u16, y, col.visible as u16, 1);
                let patch = row.patch(column, col.index);
                buf.set_style(rect, patch);
                if let Some((_, edit)) = self
                    .editor
                    .filter(|(key, _)| key.row == id && key.column == column)
                {
                    crate::Input::new(edit).focused(true).render(rect, buf);
                    continue;
                }
                let mut rect = rect;
                let mut skip = col.skipped;
                if self.tree_column == Some(column) {
                    if let Some(outline) = self.source.outline(src) {
                        outline.draw(buf, &mut rect, &mut skip);
                        if rect.is_empty() {
                            continue;
                        }
                    }
                }
                paint::value(
                    buf.row_slice_mut(y, rect.x..rect.right()),
                    skip,
                    self.source.cell(src, column),
                );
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
