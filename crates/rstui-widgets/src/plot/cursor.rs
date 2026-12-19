//! Live follow, historical selection, range brushing and pinned comparisons.
use super::{PlotArea, PlotSample, PlotScale, TimeSeries};
use rstui_core::{
    Buffer, Color, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Modifier, Position, Rect, Style,
};
use std::{num::NonZeroUsize, ops::Range};

/// Independent patches for the brush, pinned column and active crosshair.
#[derive(Debug, Clone, Copy)]
pub struct CrosshairStyle {
    /// Inclusive brushed range.
    pub brush: Style,
    /// An earlier observation kept for comparison.
    pub pinned: Style,
    /// Cursor column and horizontal rule.
    pub cursor: Style,
}
impl Default for CrosshairStyle {
    fn default() -> Self {
        Self {
            brush: Style::new().bg(Color::DarkGray),
            pinned: Style::new().bg(Color::Blue),
            cursor: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
}

/// State for one bounded series and any linked panes using the same IDs.
/// Live mode tracks the newest point. Selecting a historical point freezes
/// the visible start ID and the currently selected ID independently.
#[derive(Debug, Clone, Copy)]
pub struct PlotCursor {
    span: NonZeroUsize,
    start: Option<u64>,
    selected: Option<u64>,
    anchor: Option<u64>,
    pinned: Option<u64>,
}
impl PlotCursor {
    /// Follow the most recent observations with this window size.
    #[must_use]
    pub fn new(span: NonZeroUsize) -> Self {
        Self {
            span,
            start: None,
            selected: None,
            anchor: None,
            pinned: None,
        }
    }
    /// Whether new observations move the cursor.
    #[must_use]
    pub fn following(&self) -> bool {
        self.selected.is_none()
    }
    /// Resume live updates. Leave an explicit comparison pin in place.
    pub fn follow(&mut self) {
        self.start = None;
        self.selected = None;
        self.anchor = None;
    }
    /// Number of observations requested in the current viewport.
    #[must_use]
    pub fn span(&self) -> usize {
        self.span.get()
    }
    /// Logical visible rows. Use the same range for a linked table.
    #[must_use]
    pub fn window(&self, series: &TimeSeries) -> Range<usize> {
        let last_start = series.len().saturating_sub(self.span());
        let start = self
            .start
            .map_or(last_start, |id| series.row(id).unwrap_or(0).min(last_start));
        start..series.len().min(start.saturating_add(self.span()))
    }
    /// X scale for the current observations. Equal timestamps get a padded domain.
    #[must_use]
    pub fn scale(&self, series: &TimeSeries) -> Option<PlotScale> {
        let rows = self.window(series);
        Some(PlotScale::linear(
            series.get(rows.start)?.x,
            series.get(rows.end.checked_sub(1)?)?.x,
        ))
    }
    /// Currently focused row, clamped to the oldest available observation on eviction.
    #[must_use]
    pub fn row(&self, series: &TimeSeries) -> Option<usize> {
        let last = series.len().checked_sub(1)?;
        Some(self.selected.map_or(last, |id| series.row(id).unwrap_or(0)))
    }
    /// Return the focused observation.
    #[must_use]
    pub fn selected(&self, series: &TimeSeries) -> Option<PlotSample> {
        series.get(self.row(series)?)
    }
    /// Return the pinned observation until it leaves the ring.
    #[must_use]
    pub fn pinned(&self, series: &TimeSeries) -> Option<PlotSample> {
        series.get(series.row(self.pinned?)?)
    }
    /// Toggle a comparison pin on the selected sample. Moving the cursor
    /// or following live updates keeps the pin on its original ID.
    pub fn toggle_pin(&mut self, series: &TimeSeries) {
        let id = self.selected(series).map(|s| s.id);
        self.pinned = if self.pinned == id { None } else { id };
    }
    /// Selected logical rows, including both brush endpoints. Eviction of
    /// either endpoint clears the range instead of reinterpreting its ID.
    #[must_use]
    pub fn brush(&self, series: &TimeSeries) -> Option<Range<usize>> {
        let a = series.row(self.anchor?)?;
        let b = series.row(self.selected?)?;
        Some(a.min(b)..a.max(b) + 1)
    }
    /// Cancel a range without moving the cursor or its pin.
    pub fn clear_brush(&mut self) {
        self.anchor = None;
    }

    /// Select a linked row by stable ID. Extend preserves a brush anchor.
    /// Returns false for an unknown ID.
    pub fn select(&mut self, series: &TimeSeries, id: u64, extend: bool) -> bool {
        let Some(row) = series.row(id) else {
            return false;
        };
        if extend {
            if self.brush(series).is_none() {
                self.anchor = self.selected(series).map(|s| s.id);
            }
        } else {
            self.anchor = None;
        }
        let rows = self.window(series);
        let first = if row < rows.start {
            row
        } else if row >= rows.end {
            (row + 1).saturating_sub(self.span())
        } else {
            rows.start
        };
        self.start = series.get(first).map(|s| s.id);
        self.selected = Some(id);
        true
    }
    /// Select the closest visible observation under a mouse press or drag.
    pub fn point(
        &mut self,
        series: &TimeSeries,
        plot: PlotArea,
        pos: Position,
        extend: bool,
    ) -> bool {
        let Some((x, _)) = plot.value_at(pos) else {
            return false;
        };
        let Some(sample) = series.nearest_in(x, self.window(series)) else {
            return false;
        };
        self.select(series, sample.id, extend)
    }
    /// Move by logical rows. A historical selection stays still while new
    /// observations arrive. Call [`Self::follow`] to resume.
    pub fn step(&mut self, series: &TimeSeries, delta: isize, extend: bool) {
        if let Some(row) = self.row(series) {
            let to = row.saturating_add_signed(delta).min(series.len() - 1);
            self.select(series, series.get(to).unwrap().id, extend);
        }
    }
    /// Move the viewport, keeping the cursor's position within the window.
    pub fn pan(&mut self, series: &TimeSeries, delta: isize) {
        if let Some(row) = self.row(series) {
            let old = self.window(series).start;
            let start = old
                .saturating_add_signed(delta)
                .min(series.len().saturating_sub(self.span()));
            self.start = series.get(start).map(|s| s.id);
            self.selected = series.get(start + row.saturating_sub(old)).map(|s| s.id);
            self.anchor = None;
        }
    }
    /// Resize around the selected observation. Live mode stays right aligned.
    pub fn zoom(&mut self, series: &TimeSeries, span: NonZeroUsize) {
        self.span = span;
        if !self.following() {
            if let Some(row) = self.row(series) {
                let start = row
                    .saturating_sub(self.span() / 2)
                    .min(series.len().saturating_sub(self.span()));
                self.start = series.get(start).map(|s| s.id);
            }
        }
    }
    /// Make exactly the brushed observations visible.
    pub fn zoom_brush(&mut self, series: &TimeSeries) -> bool {
        let Some(range) = self.brush(series) else {
            return false;
        };
        self.span = NonZeroUsize::new(range.len()).unwrap();
        self.start = series.get(range.start).map(|s| s.id);
        self.anchor = None;
        true
    }
    /// Handle navigation keys on a focused chart. Shift+arrows extend the
    /// brush. Page Up/Down pan. +/- zoom. Enter opens the brushed range,
    /// Space toggles a pin and End follows the latest observation.
    pub fn key(&mut self, series: &TimeSeries, event: KeyEvent) -> bool {
        if event.kind == KeyEventKind::Release || series.is_empty() {
            return false;
        }
        let shift = event.modifiers == KeyModifiers::SHIFT;
        if !event.modifiers.is_empty() && !shift {
            return false;
        }
        match event.code {
            KeyCode::Left => self.step(series, -1, shift),
            KeyCode::Right => self.step(series, 1, shift),
            KeyCode::Char('+') => {
                self.zoom(series, NonZeroUsize::new(self.span().div_ceil(2)).unwrap())
            }
            _ if shift => return false,
            KeyCode::Home => {
                self.select(series, series.get(0).unwrap().id, false);
            }
            KeyCode::End => self.follow(),
            KeyCode::PageUp => self.pan(series, -(self.span().min(series.len()) as isize)),
            KeyCode::PageDown => self.pan(series, self.span().min(series.len()) as isize),
            KeyCode::Char('-') => self.zoom(
                series,
                NonZeroUsize::new(self.span().saturating_mul(2).min(series.capacity())).unwrap(),
            ),
            KeyCode::Char(' ') if event.kind == KeyEventKind::Press => self.toggle_pin(series),
            KeyCode::Enter => return self.zoom_brush(series),
            KeyCode::Esc if self.anchor.is_some() => self.clear_brush(),
            _ => return false,
        }
        true
    }
    /// Patch, in order, the range, pin and crosshair. All original glyphs
    /// remain available, including other layers. A hidden pin still resolves
    /// through [`Self::pinned`] for a readout.
    pub fn paint(
        &self,
        series: &TimeSeries,
        plot: PlotArea,
        buf: &mut Buffer,
        styles: CrosshairStyle,
    ) {
        let r = plot.rect;
        if r.is_empty() {
            return;
        }
        if let Some(span) = self.brush(series) {
            let x = [
                series.get(span.start).unwrap().x,
                series.get(span.end - 1).unwrap().x,
            ];
            if let Some(area) = plot.inset(x, plot.y.domain()) {
                buf.set_style(area, styles.brush);
            }
        }
        if let Some(x) = self.pinned(series).and_then(|s| plot.column(s.x)) {
            buf.set_style(Rect::new(x, r.y, 1, r.height), styles.pinned);
        }
        if let Some(sample) = self.selected(series) {
            if let Some(x) = plot.column(sample.x) {
                buf.set_style(Rect::new(x, r.y, 1, r.height), styles.cursor);
                if let Some(y) = plot.row(sample.y) {
                    buf.set_style(Rect::new(r.x, y, r.width, 1), styles.cursor);
                }
            }
        }
    }
}
