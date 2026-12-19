//! A million-row, hundred-column read-only table. Uniform axes keep
//! just the lengths. Generate the cells intersecting the viewport and
//! pin the header, even when jumping straight to the last row.

use std::cell::Cell;

use rstui_core::{Constraint, InlineText, KeyCode, Rect, VirtualAxis};
use rstui_runtime::Frame;
use rstui_widgets::{
    Block, BorderType, DataTableState, Scrollbar, ScrollbarOrientation, VirtualGrid,
};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

const ROWS: usize = 1_000_000;
const COLS: usize = 100;
const STRIDE: usize = 13;

#[derive(Debug)]
pub(crate) struct State {
    grid: DataTableState,
    body_rows: Cell<usize>,
    body_cols: Cell<usize>,
    labels: [InlineText<4>; COLS],
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            grid: DataTableState::new(),
            body_rows: Cell::new(20),
            body_cols: Cell::new(1),
            labels: std::array::from_fn(|i| InlineText::new(format_args!("c{i}"))),
        }
    }

    fn metrics(&self) -> (usize, usize) {
        (ROWS, self.body_rows.get().max(1))
    }

    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        let (total, rows) = self.metrics();
        match code {
            KeyCode::Up => self.grid.scroll_by(-1, total, rows),
            KeyCode::Down => self.grid.scroll_by(1, total, rows),
            KeyCode::PageUp => self.grid.scroll_by(-(rows as isize), total, rows),
            KeyCode::PageDown => self.grid.scroll_by(rows as isize, total, rows),
            KeyCode::Home => self.grid.scroll_to_top(),
            KeyCode::End => self.grid.scroll_to_end(total, rows),
            KeyCode::Left => self.grid.scroll_columns_by(-1, COLS, self.body_cols.get()),
            KeyCode::Right => self.grid.scroll_columns_by(1, COLS, self.body_cols.get()),
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    pub(crate) fn on_scroll(&mut self, up: bool) {
        let (total, rows) = self.metrics();
        self.grid.scroll_by(if up { -3 } else { 3 }, total, rows);
    }

    fn layout(area: Rect) -> [Rect; 2] {
        let [grid, help] =
            rstui_core::Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
        [grid, help]
    }

    pub(crate) fn view(&self, theme: &Theme, frame: &mut Frame<'_>, area: Rect) {
        let [grid_area, help_area] = Self::layout(area);
        // body = inner height minus the rounded border (2) and the header (1).
        let body_h = (grid_area.height.saturating_sub(3)).max(1) as usize;
        self.body_rows.set(body_h);

        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .style(theme.body());
        let inner = block.inner(grid_area);
        frame.render_widget(block, grid_area);
        let body_w = (usize::from(inner.width) / STRIDE).clamp(1, COLS);
        self.body_cols.set(body_w);
        let total = ROWS;
        let off = self.grid.offset().min(total.saturating_sub(body_h));
        let col0 = self.grid.col_offset().min(COLS - body_w);
        let rows = VirtualAxis::uniform(ROWS + 1, 1);
        let columns = VirtualAxis::uniform(COLS, STRIDE);
        let mut last = 0;
        let mut prefix = InlineText::<12>::new(format_args!(""));
        let grid = VirtualGrid::new(&rows, &columns, |row, col, rect, buf| {
            if row.index == 0 {
                let label = InlineText::<12>::new(format_args!("col {}", col.index));
                for (cell, ch) in buf
                    .row_slice_mut(rect.y, rect.x..rect.right())
                    .iter_mut()
                    .zip(label.chars().skip(col.skipped))
                {
                    cell.symbol = ch;
                }
                return;
            }
            if last != row.index {
                last = row.index;
                prefix = InlineText::new(format_args!("r{}·", last - 1));
            }
            let text = prefix
                .chars()
                .chain(self.labels[col.index].chars())
                .skip(col.skipped);
            for (cell, ch) in buf
                .row_slice_mut(rect.y, rect.x..rect.right())
                .iter_mut()
                .zip(text)
            {
                cell.symbol = ch;
            }
        })
        .pinned(1, 0, 0, 0)
        .offsets(off, col0 * STRIDE);
        if !inner.is_empty() {
            frame
                .buffer_mut()
                .set_style(Rect::new(inner.x, inner.y, inner.width, 1), theme.caption());
        }
        frame.render_widget(grid, inner);

        // DT-OPT-4: scrollbars are pure projections of the true full-size
        // metrics (the widget draws none), overlaid on the rounded border.
        if grid_area.width > 2 && grid_area.height > 2 {
            frame.render_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .content_length(total)
                    .viewport_length(body_h)
                    .position(off)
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
                    .content_length(COLS)
                    .viewport_length(body_w)
                    .position(col0)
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

        let help = InlineText::<256>::new(format_args!(
            "{ROWS} rows × {COLS} cols — generated on demand (VirtualGrid), \
             never materialized · ↑↓/PgUp/PgDn/Home/End rows · ←→ cols \
             (col {col0}) · row {off}",
        ));
        frame.buffer_mut().set_style(help_area, theme.caption());
        frame.render_widget(help.as_str(), help_area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Generate the far corner and frozen header without visiting
    /// intermediate rows or materializing a projection.
    #[test]
    fn windows_a_deep_band_from_the_generator_without_materializing() {
        use rstui_core::{Terminal, TestBackend};
        let mut st = State::new();
        let mut term = Terminal::new(TestBackend::new(400, 120)).unwrap();
        let theme = Theme::new(crate::theme::Mode::Dark);
        let draw = |term: &mut Terminal<TestBackend>, st: &State| {
            term.draw(|frame| st.view(&theme, frame, frame.area()))
                .unwrap();
            term.backend().to_string()
        };
        let start = draw(&mut term, &st);
        assert!(start.contains("col 0"));
        assert!(start.contains("r0·c0"));
        st.on_key(KeyCode::End);
        for _ in 0..COLS {
            st.on_key(KeyCode::Right);
        }
        let end = draw(&mut term, &st);
        assert!(end.contains("r999999·c99"));
        assert!(end.contains("col 99"));
        assert!(!end.contains("r0·c0"));
        st.on_key(KeyCode::Left);
        assert!(!draw(&mut term, &st).contains("r999999·c99"));
    }

    /// The scroll contract is total and clamped over a million rows / a
    /// hundred columns (the keys `view()` reads back for the scrollbars).
    #[test]
    fn scroll_keys_are_total_and_clamped() {
        let mut st = State::new();
        st.body_rows.set(40);
        st.on_key(KeyCode::Down);
        assert_eq!(st.grid.offset(), 1);
        st.on_key(KeyCode::PageDown);
        assert_eq!(st.grid.offset(), 41);
        st.on_key(KeyCode::Home);
        assert_eq!(st.grid.offset(), 0);
        st.on_key(KeyCode::End);
        assert_eq!(
            st.grid.offset(),
            ROWS - 40,
            "End parks the last full window"
        );
        st.on_key(KeyCode::Up); // can't over-scroll past the top
        st.on_key(KeyCode::Home);
        assert_eq!(st.grid.offset(), 0);

        assert_eq!(st.grid.col_offset(), 0);
        st.on_key(KeyCode::Right);
        assert_eq!(st.grid.col_offset(), 1);
        st.on_key(KeyCode::Left);
        st.on_key(KeyCode::Left); // clamped, never negative/panics
        assert_eq!(st.grid.col_offset(), 0);

        assert!(
            !st.on_key(KeyCode::Char('z')).handled,
            "an unhandled key is ignored so the shell can act"
        );
    }
}
