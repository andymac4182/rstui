//! The comprehensive [`DataTable`] showcase: a sortable / filterable /
//! groupable, virtualized, mouse-hit-testable grid whose cells are **real
//! form fields** — an editable text `name`, a [`Select`](rstui_widgets::Select)
//! dropdown `role`, a [`Checkbox`](rstui_widgets::Checkbox) `active` — beside
//! a grouped `team`.
//!
//! Every bit of interaction — sort, filter, group/collapse, scroll,
//! selection, the in-progress text edit, *and* the open dropdown — is plain
//! caller-owned [`DataTableState`] / [`TextEdit`] / [`CellSelectState`]
//! mutated only here. The reducer reuses a [`DataProjection`] across
//! query changes. Editing, toggling a checkbox and choosing an option
//! all update the plain row text in place.

use rstui_core::{
    Constraint, InlineText, KeyCode, Layout, Position, Rect, TextEdit, format_inline,
};
use rstui_runtime::Frame;
#[cfg(test)]
use rstui_widgets::data_table::project;
use rstui_widgets::{
    Block, BorderType, CellField, CellSelectState, DataColumn, DataProjection, DataRow, DataTable,
    DataTableHit, DataTableState, Paragraph, Scrollbar, ScrollbarOrientation, SortDirection,
    VisualRow, Wrap, cell_truthy,
};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

const HEADERS: [&str; 4] = ["name", "role", "team", "active"];
/// The `role` dropdown's options (also the seed values).
const ROLES: [&str; 6] = ["Engineer", "Designer", "SRE", "PM", "Analyst", "Lead"];

/// A tiny employee directory — `name`, `role` (dropdown), `team` (group),
/// `active` (checkbox). Enough rows to make the virtualized scroll visible.
const DATA: [[&str; 4]; 18] = [
    ["Ada", "Engineer", "Platform", "true"],
    ["Bo", "Designer", "Product", "true"],
    ["Cy", "SRE", "Platform", "false"],
    ["Di", "PM", "Product", "true"],
    ["Eve", "Engineer", "Platform", "false"],
    ["Fox", "Analyst", "Data", "true"],
    ["Gem", "Engineer", "Data", "true"],
    ["Hal", "SRE", "Platform", "false"],
    ["Ivy", "Designer", "Product", "true"],
    ["Jo", "Engineer", "Data", "true"],
    ["Kai", "Lead", "Platform", "true"],
    ["Lee", "Analyst", "Data", "false"],
    ["Mia", "PM", "Product", "true"],
    ["Ned", "Engineer", "Platform", "true"],
    ["Oz", "SRE", "Data", "false"],
    ["Pia", "Designer", "Product", "true"],
    ["Quinn", "Engineer", "Platform", "false"],
    ["Ravi", "Lead", "Data", "true"],
];

#[derive(Debug, Clone, Copy)]
enum ColumnDrag {
    Move {
        from: usize,
        over: Option<usize>,
        moved: bool,
    },
    Resize {
        left: usize,
        drag: rstui_widgets::ResizeDrag,
        at: Position,
    },
}

/// Everything the grid screen owns. The widget reads it; only `on_*`
/// mutates it.
#[derive(Debug)]
pub(crate) struct State {
    columns: Vec<DataColumn<'static>>,
    rows: Vec<DataRow<'static>>,
    grid: DataTableState,
    /// The `name` text editor (borrowed by the widget while editing).
    edit: TextEdit,
    /// The `role` dropdown's open/highlight (borrowed while open).
    choice: CellSelectState,
    visual: DataProjection,
    /// The column `s`/`e` act on (the keyboard's "active column").
    active_col: usize,
    /// `/` filter-entry mode: typed chars extend the filter live.
    filtering: bool,
    /// `G` opens the modal group/sort config panel overlay.
    config_open: bool,
    /// Body rows the last `view` showed — so `on_scroll`/paging know the
    /// viewport length without an area (the lib.rs geom-cache idiom).
    body_rows: std::cell::Cell<usize>,
    /// The source column of an in-flight header drag (mouse-down on a
    /// header claims the press→drag→release gesture for a column reorder).
    col_drag: Option<ColumnDrag>,
}

impl State {
    /// A fresh grid: the directory unsorted, ungrouped, nothing selected.
    pub(crate) fn new() -> Self {
        let columns = vec![
            DataColumn::new(HEADERS[0])
                .width(Constraint::Length(8))
                .editable(true),
            DataColumn::new(HEADERS[1])
                .width(Constraint::Length(12))
                .field(CellField::select(ROLES)),
            DataColumn::new(HEADERS[2]).width(Constraint::Length(10)),
            DataColumn::new(HEADERS[3])
                .width(Constraint::Length(8))
                .field(CellField::Checkbox),
        ];
        let rows: Vec<DataRow<'static>> = DATA
            .iter()
            .map(|r| DataRow::text(r.iter().copied()))
            .collect();
        let grid = DataTableState::new();
        let mut visual = DataProjection::default();
        visual.rebuild(&columns, &rows, &grid);
        Self {
            columns,
            rows,
            grid,
            edit: TextEdit::new(),
            choice: CellSelectState::new(),
            visual,
            active_col: 0,
            filtering: false,
            config_open: false,
            body_rows: std::cell::Cell::new(10),
            col_drag: None,
        }
    }

    /// Re-run the pure pipeline after any data/spec change.
    fn reproject(&mut self) {
        self.visual.rebuild(&self.columns, &self.rows, &self.grid);
    }

    /// The source-row index the selection points at, if it is a data row.
    fn selected_source(&self) -> Option<usize> {
        match self.visual.rows().get(self.grid.selected()?)? {
            VisualRow::Data { source } => Some(*source),
            VisualRow::Group { .. } => None,
        }
    }

    fn options(&self, col: usize) -> Option<&[std::borrow::Cow<'static, str>]> {
        match self.columns.get(col)?.cell_field() {
            CellField::Select(opts) => Some(opts),
            _ => None,
        }
    }

    fn cell_index(&self, column: usize) -> usize {
        self.columns
            .get(column)
            .map_or(column, |c| c.cell_index(column))
    }

    /// Activate the selected cell's control, dispatching on its field kind:
    /// checkbox → toggle, dropdown → open, editable text → begin edit.
    fn activate(&mut self) -> ScreenOutcome {
        let Some(src) = self.selected_source() else {
            return ScreenOutcome::ignored();
        };
        let col = self.active_col;
        let cell = self.cell_index(col);
        match self.columns.get(col).map(DataColumn::cell_field) {
            Some(CellField::Checkbox) => {
                let now = !self.rows[src]
                    .cell_text(cell)
                    .is_some_and(|v| cell_truthy(&v));
                self.rows[src].set_text(cell, if now { "true" } else { "false" });
                self.reproject();
                ScreenOutcome::with_toast(
                    rstui_widgets::ToastLevel::Info,
                    format_inline!("active = {now}"),
                )
            }
            Some(CellField::Select(options)) => {
                let cur = self.rows[src]
                    .cell_text(cell)
                    .and_then(|value| options.iter().position(|x| *x == value));
                self.grid.begin_edit(src, col);
                self.choice.open(cur);
                ScreenOutcome::consumed()
            }
            _ if self.columns.get(col).is_some_and(DataColumn::is_editable) => {
                self.edit.clear();
                if let Some(seed) = self.rows[src].cell_text(cell) {
                    self.edit.insert_str(&seed);
                }
                self.grid.begin_edit(src, col);
                ScreenOutcome::consumed()
            }
            _ => ScreenOutcome::ignored(),
        }
    }

    /// Commit the open dropdown: write the highlighted option back.
    fn commit_choice(&mut self) -> ScreenOutcome {
        let Some((_, col)) = self.grid.editing() else {
            return ScreenOutcome::ignored();
        };
        let count = self.options(col).map_or(0, <[_]>::len);
        let picked = self.choice.choose(count);
        self.finish_choice(picked)
    }

    /// A click chose option `index` directly (the mouse dual of
    /// `commit_choice` — `DataTable::hit` already mapped the panel click to
    /// the exact option, so there is no off-by-the-row-below).
    fn pick_option(&mut self, index: usize) -> ScreenOutcome {
        self.finish_choice(Some(index))
    }

    fn finish_choice(&mut self, picked: Option<usize>) -> ScreenOutcome {
        let Some((src, col)) = self.grid.commit_edit() else {
            return ScreenOutcome::ignored();
        };
        self.choice.close();
        if let (Some(CellField::Select(options)), Some(index)) =
            (self.columns.get(col).map(DataColumn::cell_field), picked)
        {
            if let Some(value) = options.get(index) {
                let cell = self.cell_index(col);
                self.rows[src].set_text(cell, value);
                let message = format_inline!("role = {value}");
                self.reproject();
                return ScreenOutcome::with_toast(rstui_widgets::ToastLevel::Success, message);
            }
        }
        ScreenOutcome::consumed()
    }

    /// Commit the in-progress text edit.
    fn commit_edit(&mut self) -> ScreenOutcome {
        let Some((src, col)) = self.grid.editing() else {
            return ScreenOutcome::ignored();
        };
        self.grid.commit_edit();
        let cell = self.cell_index(col);
        self.rows[src].set_text(cell, self.edit.value());
        self.reproject();
        ScreenOutcome::with_toast(rstui_widgets::ToastLevel::Success, "cell updated")
    }

    /// A paste lands in the in-progress cell editor. The grid itself is
    /// tabular, not free text, so a paste is only meaningful while a cell
    /// is being edited (the focused-editable rule `Forms`/`Logs` follow);
    /// otherwise it is a no-op. Wiring this is what makes `Ctrl+V` /
    /// bracketed paste actually work on the Data Grid — it is a
    /// text-entry screen ([`Screen::is_text_entry`]) so the shell binds
    /// the clipboard chords there, and the paste must have somewhere to go.
    pub(crate) fn on_paste(&mut self, text: &str) {
        if self.grid.editing().is_some() {
            self.edit.insert_str(text);
        }
    }

    /// Cut `sel` from the in-progress cell editor. `false` (the caller then
    /// toasts "Copied", not "Cut") when no cell is being edited — a stream
    /// selection over the *rendered* grid has no editable buffer to remove
    /// from, exactly like a read-only screen.
    pub(crate) fn cut(&mut self, sel: &str) -> bool {
        if self.grid.editing().is_some() {
            crate::screens::cut_field(&mut self.edit, sel)
        } else {
            false
        }
    }

    /// `(grid, help, readout)` from the screen area — one definition so
    /// `view` and `on_click` hit-test identically (the forms.rs idiom).
    fn layout(area: Rect) -> [Rect; 3] {
        let [grid, help, readout] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .areas(area);
        [grid, help, readout]
    }

    /// Route a key to the grid.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        let vlen = self.visual.rows().len();
        let rows = self.body_rows.get().max(1);

        // 1. An open dropdown owns navigation until a choice is made.
        if self.choice.is_open() {
            let len = self
                .grid
                .editing()
                .and_then(|(_, c)| self.options(c))
                .map_or(0, |o| o.len());
            match code {
                KeyCode::Up => {
                    self.choice.move_highlight(-1, len);
                    self.choice.reveal(6, len);
                }
                KeyCode::Down => {
                    self.choice.move_highlight(1, len);
                    self.choice.reveal(6, len);
                }
                KeyCode::Enter => return self.commit_choice(),
                _ => return ScreenOutcome::ignored(),
            }
            return ScreenOutcome::consumed();
        }

        // 2. A text edit routes keystrokes to the borrowed TextEdit.
        if self.grid.editing().is_some() {
            match code {
                KeyCode::Enter => return self.commit_edit(),
                KeyCode::Backspace => {
                    self.edit.delete_backward();
                }
                KeyCode::Left => {
                    self.edit.move_left();
                }
                KeyCode::Right => {
                    self.edit.move_right();
                }
                KeyCode::Char(c) => self.edit.insert_char(c),
                _ => return ScreenOutcome::ignored(),
            }
            return ScreenOutcome::consumed();
        }

        // 3. Filter-entry mode (`/`).
        if self.filtering {
            match code {
                KeyCode::Enter => self.filtering = false,
                KeyCode::Backspace => {
                    self.grid.pop_filter();
                    self.reproject();
                }
                KeyCode::Char(c) => {
                    self.grid.push_filter(c);
                    self.reproject();
                }
                _ => return ScreenOutcome::ignored(),
            }
            return ScreenOutcome::consumed();
        }

        // 4. Command mode.
        match code {
            KeyCode::Up => {
                self.grid.move_selection(-1, vlen);
                self.grid.reveal_selected(rows, vlen);
            }
            KeyCode::Down => {
                self.grid.move_selection(1, vlen);
                self.grid.reveal_selected(rows, vlen);
            }
            // DT-OPT-3/4: horizontal column window. ←→ scroll which columns
            // are on screen; the bottom Scrollbar (view()) projects it.
            KeyCode::Left => self.grid.scroll_columns_by(-1, self.columns.len(), 1),
            KeyCode::Right => self.grid.scroll_columns_by(1, self.columns.len(), 1),
            KeyCode::PageUp => self.grid.scroll_by(-(rows as isize), vlen, rows),
            KeyCode::PageDown => self.grid.scroll_by(rows as isize, vlen, rows),
            KeyCode::Char('[') => self.active_col = self.active_col.saturating_sub(1),
            KeyCode::Char(']') => {
                self.active_col = (self.active_col + 1).min(self.columns.len().saturating_sub(1));
            }
            KeyCode::Char('s') => {
                self.grid.toggle_sort(self.active_col);
                self.reproject();
            }
            KeyCode::Char('o') => {
                let g = if self.grid.grouped_by().is_some() {
                    None
                } else {
                    (0..self.columns.len()).find(|&col| self.label(col) == "team")
                };
                self.grid.set_group_by(g);
                self.reproject();
            }
            KeyCode::Char('c') => {
                if let Some(VisualRow::Group { key, .. }) =
                    self.grid.selected().and_then(|i| self.visual.rows().get(i))
                {
                    self.grid.toggle_collapse_ref(key);
                    self.reproject();
                }
            }
            KeyCode::Char('/') => {
                self.filtering = true;
                self.grid.clear_filter();
                self.reproject();
            }
            // The modal group/sort config panel — pick the group column and
            // the (multi-key) sort independently. Mouse-driven once open.
            KeyCode::Char('G') => self.config_open = !self.config_open,
            KeyCode::Char('e' | ' ') | KeyCode::Enter => return self.activate(),
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    // These demo headings are single plain spans. Read them in the
    // current order, including after any number of drag operations.
    fn label(&self, column: usize) -> &str {
        self.columns
            .get(column)
            .and_then(|c| c.header().spans.first())
            .map_or("?", |span| span.content.as_ref())
    }

    /// Share geometry across painting, capture, feedback and release.
    fn table(&self) -> DataTable<'_> {
        DataTable::new(&self.columns, &self.rows, self.visual.rows(), &self.grid)
            .edit(&self.edit)
            .cell_select(&self.choice)
            .config(self.config_open)
            .block(Block::bordered().border_type(BorderType::Rounded))
    }

    fn hit_test(&self, content: Rect, pos: Position) -> Option<DataTableHit> {
        self.table().hit(Self::layout(content)[0], pos)
    }

    fn header_at(&self, content: Rect, pos: Position) -> Option<usize> {
        match self.hit_test(content, pos) {
            Some(DataTableHit::Header(col)) => Some(col),
            _ => None,
        }
    }

    /// Drop pointer capture without applying a move or a click.
    pub(crate) fn cancel_drag(&mut self) {
        self.col_drag = None;
    }

    /// Mouse-down on a column **header** claims the press→drag→release
    /// gesture (return *consumed* so the shell routes the drag/release here
    /// instead of starting a text selection). A press anywhere else is
    /// ignored so the normal click/edit/selection path is unchanged.
    pub(crate) fn on_press(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        if let Some((left, drag)) = self.table().column_resize_at(Self::layout(content)[0], pos) {
            self.col_drag = Some(ColumnDrag::Resize {
                left,
                drag,
                at: pos,
            });
            return ScreenOutcome::consumed();
        }
        self.col_drag = self.header_at(content, pos).map(|from| ColumnDrag::Move {
            from,
            over: Some(from),
            moved: false,
        });
        if self.col_drag.is_some() {
            ScreenOutcome::consumed()
        } else {
            ScreenOutcome::ignored()
        }
    }

    pub(crate) fn on_pointer_drag(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        match self.col_drag {
            None => return ScreenOutcome::ignored(),
            Some(ColumnDrag::Resize { left, drag, .. }) => {
                self.col_drag = Some(ColumnDrag::Resize {
                    left,
                    drag,
                    at: pos,
                });
            }
            Some(ColumnDrag::Move { from, moved, .. }) => {
                let over = self.header_at(content, pos);
                self.col_drag = Some(ColumnDrag::Move {
                    from,
                    over,
                    moved: moved || over != Some(from),
                });
            }
        }
        ScreenOutcome::consumed()
    }

    /// The table and sidebar remain cached while these highlights move.
    pub(crate) fn view_drag(&self, theme: &Theme, frame: &mut Frame<'_>, content: Rect) {
        let Some(drag) = self.col_drag else {
            return;
        };
        let grid = Self::layout(content)[0];
        let table = self.table();
        let buf = frame.buffer_mut();
        match drag {
            ColumnDrag::Resize { left, drag, at } => {
                if let Some(source) = table.header_rect(grid, left) {
                    let x = source.x.saturating_add(drag.size_at(at));
                    let guide = Rect::new(x, source.y, 1, grid.height.saturating_sub(2));
                    buf.paint_region(guide, '│', theme.selection());
                }
            }
            ColumnDrag::Move { from, over, .. } => {
                if let Some(source) = table.header_rect(grid, from) {
                    buf.set_style(source, theme.accent_text());
                }
                if let Some(target) = over.and_then(|to| table.header_rect(grid, to)) {
                    buf.set_style(target, theme.selection());
                }
            }
        }
    }

    /// Releasing on empty space or dragging back to the origin cancels
    /// the operation. A click that stayed in the header toggles sorting.
    pub(crate) fn on_release(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let (from, moved) = match self.col_drag.take() {
            None => return ScreenOutcome::ignored(),
            Some(ColumnDrag::Resize { left, drag, .. }) => {
                let (a, b) = drag.sizes_at(pos);
                if a != drag.initial() {
                    self.columns[left].set_width(Constraint::Length(a));
                    self.columns[left + 1].set_width(Constraint::Length(b));
                }
                return ScreenOutcome::consumed();
            }
            Some(ColumnDrag::Move { from, moved, .. }) => (from, moved),
        };
        let Some(to) = self.header_at(content, pos) else {
            return ScreenOutcome::consumed();
        };
        if from == to {
            if !moved {
                self.active_col = from;
                self.grid.toggle_sort(from);
                self.reproject();
            }
            return ScreenOutcome::consumed();
        }
        self.grid.move_column(&mut self.columns, from, to);
        // Keep the draft and any open choice on the same source cell,
        // even when another header crosses the edited column.
        self.active_col = self.grid.editing().map_or(to, |(_, col)| col);
        // The keys follow their cells and the filter searches every
        // column. The projected data indices and group rows stay valid.
        ScreenOutcome::with_toast(
            crate::screens::ToastLevel::Info,
            format_inline!("Moved column to position {}", to + 1),
        )
    }

    pub(crate) fn on_click(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let hit = self.hit_test(content, pos);
        match hit {
            // ---- the modal group/sort config panel ----
            Some(DataTableHit::ConfigGroup(col)) => {
                // Toggle this column as the (independent) group column.
                let g = (self.grid.grouped_by() != Some(col)).then_some(col);
                self.grid.set_group_by(g);
                self.reproject();
                ScreenOutcome::consumed()
            }
            Some(DataTableHit::ConfigSort(col)) => {
                // Cycle this column in the ordered sort keys:
                // absent → Ascending → Descending → removed.
                self.grid.toggle_sort_key(col);
                self.reproject();
                ScreenOutcome::consumed()
            }
            Some(DataTableHit::ConfigGroupDirection) => {
                self.grid.toggle_group_direction();
                self.reproject();
                ScreenOutcome::consumed()
            }
            Some(DataTableHit::ConfigClose) => {
                self.config_open = false;
                ScreenOutcome::consumed()
            }
            Some(DataTableHit::Header(col)) => {
                self.active_col = col;
                self.grid.toggle_sort(col);
                self.reproject();
                ScreenOutcome::consumed()
            }
            Some(DataTableHit::Group(visual)) => {
                self.grid.select(Some(visual));
                if let Some(VisualRow::Group { key, .. }) = self.visual.rows().get(visual) {
                    self.grid.toggle_collapse_ref(key);
                    self.reproject();
                }
                ScreenOutcome::consumed()
            }
            Some(DataTableHit::DropdownOption { index, .. }) => self.pick_option(index),
            Some(DataTableHit::Cell { visual, column, .. }) => {
                self.grid.select(Some(visual));
                self.active_col = column;
                self.activate()
            }
            None => ScreenOutcome::ignored(),
        }
    }

    /// Wheel scroll — fast, virtualized (the whole point of the grid).
    pub(crate) fn on_scroll(&mut self, up: bool) {
        let vlen = self.visual.rows().len();
        let rows = self.body_rows.get().max(1);
        self.grid.scroll_by(if up { -3 } else { 3 }, vlen, rows);
    }

    /// Draw the grid, a keymap hint, and a live state readout.
    pub(crate) fn view(&self, theme: &Theme, frame: &mut Frame<'_>, area: Rect) {
        let [grid_area, help_area, readout] = Self::layout(area);
        self.body_rows
            .set((grid_area.height.saturating_sub(3)).max(1) as usize);

        frame.render_widget(
            self.table()
                .style(theme.body())
                .header_style(theme.caption())
                .group_style(theme.border_focused())
                .highlight_style(theme.focus_field()),
            grid_area,
        );

        // DT-OPT-4: scrollbars are caller-composed pure projections of the
        // grid's own scroll metrics (`DataTable`/`DataTableState` draw none —
        // the `logs.rs` discipline). Vertical = projected rows vs the visible
        // body window; horizontal = the DT-OPT-3 column window. Both overlay
        // the rounded border edges.
        if grid_area.width > 2 && grid_area.height > 2 {
            frame.render_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .content_length(self.visual.rows().len())
                    .viewport_length(self.body_rows.get().max(1))
                    .position(self.grid.offset())
                    .style(theme.body())
                    .thumb_style(theme.border_focused()),
                Rect::new(
                    grid_area.right().saturating_sub(1),
                    grid_area.y.saturating_add(1),
                    1,
                    grid_area.height.saturating_sub(2),
                ),
            );
            frame.render_widget(
                Scrollbar::new(ScrollbarOrientation::HorizontalBottom)
                    .content_length(self.columns.len())
                    .viewport_length(1)
                    .position(self.grid.col_offset())
                    .style(theme.body())
                    .thumb_style(theme.border_focused()),
                Rect::new(
                    grid_area.x.saturating_add(1),
                    grid_area.bottom().saturating_sub(1),
                    grid_area.width.saturating_sub(2),
                    1,
                ),
            );
        }

        let active = self.label(self.active_col);
        let hint: InlineText<192> = if self.config_open {
            "group/sort panel — click G | sort per column · order row · outside: close".into()
        } else if self.choice.is_open() {
            "dropdown — ↑↓ highlight · Enter choose".into()
        } else if self.grid.editing().is_some() {
            "editing — type · ←→ caret · Backspace · Enter save".into()
        } else if self.filtering {
            "filter — type to match · Backspace · Enter done".into()
        } else {
            InlineText::new(format_args!(
                "↑↓ select · ←→ cols · [ ] col=({active}) · drag header to move · gap to resize · s sort · o group · c collapse · / filter · G panel · Space/e field"
            ))
        };
        let buf = frame.buffer_mut();
        if !help_area.is_empty() {
            buf.set_str_clipped(
                help_area.position(),
                help_area.width,
                hint.as_str(),
                theme.caption(),
            );
        }

        let sort = match self.grid.sort() {
            None => "none".into(),
            Some((c, SortDirection::Ascending)) => format_inline!("{}▲", self.label(c)),
            Some((c, SortDirection::Descending)) => format_inline!("{}▼", self.label(c)),
        };
        let filter = match self.grid.filter() {
            "" => "-".into(),
            f => format_inline!("{f:?}"),
        };
        let group = self.grid.grouped_by().map_or("none", |c| self.label(c));
        let label = InlineText::<256>::new(format_args!(
            "live model → sort={sort} filter={filter} group={group} \
             rows={} sel={:?} fields: name=text role=▾ active=☑",
            self.visual.rows().len(),
            self.grid.selected(),
        ));
        Paragraph::render_plain(
            &label,
            theme.caption(),
            Some(Wrap { trim: true }),
            readout,
            buf,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::new(19, 4, 370, 110)
    }

    fn header(state: &State, col: usize) -> Position {
        state
            .table()
            .header_rect(State::layout(area())[0], col)
            .unwrap()
            .position()
    }

    #[test]
    fn dragging_a_header_preserves_the_derived_rows_selection_and_column_identities() {
        let mut s = State::new();
        s.grid.set_sort_keys([
            (0, SortDirection::Descending),
            (1, SortDirection::Ascending),
        ]);
        s.grid.set_filter("e");
        s.grid.set_group_by(Some(2));
        s.grid.toggle_collapse("Product");
        s.grid.select(Some(1));
        s.reproject();
        let rows = s.visual.rows().to_vec();
        let source = s.rows.clone();
        let selected = s.selected_source();
        for (from, to) in [(2, 0), (1, 3), (3, 0), (0, 2), (2, 1)] {
            let (press, release) = (header(&s, from), header(&s, to));
            let label = s.label(from).to_owned();
            assert!(s.on_press(press, area()).handled);
            assert!(s.on_pointer_drag(release, area()).handled);
            assert!(matches!(s.col_drag, Some(ColumnDrag::Move{over:Some(t),..}) if t == to));
            assert!(s.on_release(release, area()).toast.is_some());
            assert_eq!(s.label(to), label);
            assert_eq!(s.rows, source);
            assert_eq!(
                s.cell_index(to),
                ["name", "role", "team", "active"]
                    .iter()
                    .position(|&n| n == label)
                    .unwrap()
            );
            assert_eq!(s.label(s.grid.grouped_by().unwrap()), "team");
            assert_eq!(s.label(s.grid.sort().unwrap().0), "name");
            assert_eq!(s.visual.rows(), rows);
            assert_eq!(s.selected_source(), selected);
            assert_eq!(s.visual.rows(), project(&s.columns, &s.rows, &s.grid));
            assert!(s.col_drag.is_none());
        }
        s.on_key(KeyCode::Char('o'));
        assert!(s.grid.grouped_by().is_none());
        s.on_key(KeyCode::Char('o'));
        assert_eq!(s.label(s.grid.grouped_by().unwrap()), "team");
    }

    #[test]
    fn moving_headers_keeps_the_draft_and_dropdown_on_their_source_cells() {
        fn move_header(s: &mut State, from: usize, to: usize) {
            let (start, end) = (header(s, from), header(s, to));
            assert!(s.on_press(start, area()).handled);
            assert!(s.on_pointer_drag(end, area()).handled);
            assert!(s.on_release(end, area()).toast.is_some());
        }

        let mut s = State::new();
        s.grid.select(Some(0));
        assert!(s.activate().handled);
        assert!(s.on_key(KeyCode::Char('!')).handled);
        move_header(&mut s, 0, 2);
        assert_eq!(s.grid.editing(), Some((0, 2)));
        assert_eq!(s.active_col, 2);
        assert_eq!(s.edit.value(), "Ada!");
        assert_eq!(s.rows[0].cell_text(0).as_deref(), Some("Ada"));
        assert!(s.on_key(KeyCode::Enter).handled);
        assert_eq!(s.rows[0].cell_text(0).as_deref(), Some("Ada!"));

        // Move "active" across the open "role" dropdown.
        s.active_col = 0;
        assert!(s.activate().handled);
        assert!(s.on_key(KeyCode::Down).handled);
        move_header(&mut s, 3, 0);
        assert!(s.choice.is_open());
        assert_eq!(s.choice.highlight(), 1);
        assert_eq!(s.grid.editing(), Some((0, 1)));
        assert_eq!(s.active_col, 1);
        // Move the open dropdown itself to the last position.
        move_header(&mut s, 1, 3);
        assert_eq!(s.grid.editing(), Some((0, 3)));
        assert_eq!(s.active_col, 3);
        assert!(s.on_key(KeyCode::Enter).handled);
        assert_eq!(s.rows[0].cell_text(1).as_deref(), Some("Designer"));
        assert_eq!(s.rows[0].cell_text(3).as_deref(), Some("true"));
        assert!(!s.choice.is_open());
        assert_eq!(s.grid.editing(), None);
        assert_eq!(s.visual.rows(), project(&s.columns, &s.rows, &s.grid));
    }

    #[test]
    fn dropped_fields_edit_their_original_row_cells() {
        let mut s = State::new();
        s.grid.select(Some(0));
        // [name, role, team, active] -> [active, name, role, team].
        assert!(s.grid.move_column(&mut s.columns, 3, 0));
        s.active_col = 0;
        assert!(s.activate().handled);
        assert_eq!(s.rows[0].cell_text(3).as_deref(), Some("false"));
        s.active_col = 1;
        assert!(s.activate().handled);
        assert_eq!(s.edit.value(), "Ada");
        s.edit.clear();
        s.edit.insert_str("Renée");
        assert!(s.commit_edit().handled);
        s.active_col = 2;
        assert!(s.activate().handled);
        assert!(s.pick_option(1).handled);
        for (column, expected) in ["Renée", "Designer", "Platform", "false"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(s.rows[0].cell_text(column).as_deref(), Some(expected));
        }
        assert_eq!(s.visual.rows(), project(&s.columns, &s.rows, &s.grid));
    }

    #[test]
    fn dragging_a_header_gap_shares_width_without_sorting_or_moving_cells() {
        let mut s = State::new();
        let left = header(&s, 0);
        let right = header(&s, 1);
        let third = header(&s, 2);
        let grab = Position::new(right.x - 1, right.y);
        let target = Position::new(right.x + 3, right.y + 1);
        assert!(s.on_press(grab, area()).handled);
        s.on_pointer_drag(target, area());
        s.cancel_drag();
        assert_eq!(header(&s, 1), right);
        assert!(s.on_press(grab, area()).handled);
        s.on_release(target, area());
        assert_eq!(header(&s, 0), left);
        assert_eq!(header(&s, 1), Position::new(right.x + 4, right.y));
        assert_eq!(header(&s, 2), third);
        assert!(s.grid.sort().is_none());
        assert_eq!(s.label(0), "name");
        assert_eq!(s.label(1), "role");
    }

    #[test]
    fn a_click_sorts_but_an_aborted_reorder_does_not() {
        let mut s = State::new();
        let (from, other) = (header(&s, 0), header(&s, 2));
        for end in [from, area().position()] {
            s.on_press(from, area());
            s.on_pointer_drag(other, area());
            s.on_release(end, area());
            assert!(s.grid.sort().is_none());
            assert_eq!(s.label(0), "name");
            assert!(s.col_drag.is_none());
        }
        s.on_press(from, area());
        s.cancel_drag();
        assert!(!s.on_release(other, area()).handled);
        assert!(s.grid.sort().is_none());
        s.on_press(from, area());
        s.on_release(from, area());
        assert_eq!(s.grid.sort(), Some((0, SortDirection::Ascending)));
    }
}
