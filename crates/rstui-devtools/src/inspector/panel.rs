//! Borrowed inspection panels for an application or a frame trace.
//!
//! A panel only describes the rows on screen. It need not build an
//! intermediate tree, format hidden rows or keep a widget alive.
use rstui_core::{Buffer, Color, Position, Rect, Style};
use std::fmt;

/// Source coordinates provided by the application. No files are read and
/// following a link always requires application handling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceLocation {
    /// Source file. May be relative to a source root.
    pub file: &'static str,
    /// One-based line.
    pub line: u32,
    /// One-based column.
    pub column: u32,
}

impl SourceLocation {
    /// Capture the caller's location.
    #[must_use]
    #[track_caller]
    pub fn here() -> Self {
        let l = std::panic::Location::caller();
        Self {
            file: l.file(),
            line: l.line(),
            column: l.column(),
        }
    }
}

/// One application-defined section of the inspector. Implementations are
/// borrowed afresh during input and drawing. Keep each panel's title unique
/// and the order stable. Implement `key` and `locate` together for mutable
/// datasets so a selection can follow the same record after changes.
pub trait InspectorPanel {
    /// Text in the tab strip.
    fn title(&self) -> &str;
    /// Number of visible rows after filtering.
    fn len(&self) -> usize;
    /// True when no rows are available.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Follow new arrivals until a row is explicitly selected.
    fn follow_tail(&self) -> bool {
        false
    }
    /// Stable identifier at a valid index. Defaults to the index.
    fn key(&self, index: usize) -> u64 {
        index as u64
    }
    /// Position in the current projection, if the row is still present.
    fn locate(&self, key: u64) -> Option<usize> {
        usize::try_from(key).ok().filter(|&i| i < self.len())
    }
    /// Write one line for this visible index. The writer clips every cell
    /// to the list pane and preserves the selection background.
    fn row(&self, index: usize, row: &mut InspectorRow<'_>);
    /// Add fields for the selection. Each takes one row in the details pane.
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>);
    /// Optional source for the selected record.
    fn source(&self, _index: usize) -> Option<SourceLocation> {
        None
    }
}

/// A clipped output cursor for one summary. Plain labels and
/// `format_args!` both write directly into terminal cells.
pub struct InspectorRow<'a> {
    buf: &'a mut Buffer,
    pos: Position,
    right: u16,
    style: Style,
}

impl<'a> InspectorRow<'a> {
    pub(super) fn new(buf: &'a mut Buffer, area: Rect, style: Style) -> Self {
        Self {
            buf,
            pos: area.position(),
            right: area.right(),
            style,
        }
    }
    /// Write a value in the row's base style.
    pub fn write(&mut self, value: impl fmt::Display) {
        self.styled(Style::new(), value);
    }
    /// Write a styled value. The row background takes precedence over the value.
    pub fn styled(&mut self, style: Style, value: impl fmt::Display) {
        if self.pos.x < self.right {
            self.pos = self.buf.set_fmt(
                self.pos,
                self.right - self.pos.x,
                format_args!("{value}"),
                style.patch(self.style),
            );
        }
    }
    /// Space left in this row, in cells.
    #[must_use]
    pub fn remaining(&self) -> u16 {
        self.right.saturating_sub(self.pos.x)
    }
}

/// A clipped detail list. Fields outside the current viewport are counted
/// without invoking `Display`.
pub struct InspectorFields<'a> {
    buf: Option<&'a mut Buffer>,
    area: Rect,
    first: usize,
    count: usize,
}

impl<'a> InspectorFields<'a> {
    pub(super) fn new(buf: &'a mut Buffer, area: Rect, first: usize) -> Self {
        Self {
            buf: Some(buf),
            area,
            first,
            count: 0,
        }
    }

    pub(super) fn counter() -> Self {
        Self {
            buf: None,
            area: Rect::ZERO,
            first: 0,
            count: 0,
        }
    }
    /// Draw a label and a value. A narrow pane gives priority to the value.
    pub fn field(&mut self, label: &str, value: impl fmt::Display) {
        let i = self.count;
        self.count = self.count.saturating_add(1);
        let Some(offset) = i.checked_sub(self.first) else {
            return;
        };
        if offset >= usize::from(self.area.height) || self.area.is_empty() {
            return;
        }
        let Some(buf) = &mut self.buf else {
            return;
        };
        let width = (self.area.width / 3).min(18);
        let y = self.area.top() + offset as u16;
        let pos = Position::new(self.area.left(), y);
        if width > 1 {
            buf.set_str_clipped(pos, width - 1, label, Style::new().fg(Color::Cyan));
        }
        buf.set_fmt(
            Position::new(pos.x + width, y),
            self.area.width - width,
            format_args!("{value}"),
            Style::new(),
        );
    }
    /// Number of fields submitted including clipped rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.count
    }
    /// True before any fields have been submitted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}
