//! A fixed-width projection. Collect hit targets while laying out the
//! lines to keep split alignment, wrapping and narrow fallback in sync.
use super::{ChangeKind, Diff, DiffLayout, DiffRow};
use rstui_core::{Buffer, Cell, Line, Position, PreparedRows, Rect, RowCache, Style, Widget};
use std::ops::Range;

/// What occupies a display row. A split replacement shares one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRowKind {
    /// File label rendered from a header pair.
    File,
    /// Patch metadata, for example a mode change.
    Metadata,
    /// Binary change notice.
    Binary,
    /// Hunk header.
    Hunk,
    /// Unchanged content.
    Context,
    /// Before-only content.
    Deletion,
    /// After-only content.
    Addition,
    /// A deletion and addition paired horizontally.
    Replacement,
    /// Missing final newline marker.
    NoNewline,
}

/// Part of a diff occupied by a hit target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffSide {
    /// A whole row, including unified content and full-width headers.
    Full,
    /// Left half of split content.
    Old,
    /// Right half of split content.
    New,
}

/// A projected row or one of its split columns. Line numbers are those
/// displayed in the gutters. Combined hunks omit parent line numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffLocation {
    /// Absolute display row, starting at zero.
    pub row: usize,
    /// Kind of the whole row, including for a split hit.
    pub kind: DiffRowKind,
    /// Selected part of this row.
    pub side: DiffSide,
    /// Line number before the change, if on the selected side.
    pub old_line: Option<u32>,
    /// Line number after the change, if on the selected side.
    pub new_line: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
struct Target {
    kind: DiffRowKind,
    old_line: Option<u32>,
    new_line: Option<u32>,
}

#[derive(Debug, Default)]
pub(super) struct Index {
    targets: Vec<Target>,
    files: Vec<usize>,
    hunks: Vec<usize>,
    layout: DiffLayout,
}

impl Index {
    pub(super) fn reserve(&mut self, n: usize, split: bool) {
        self.layout = if split {
            DiffLayout::Split
        } else {
            DiffLayout::Unified
        };
        self.targets.reserve(n);
    }

    pub(super) fn push(&mut self, row: &DiffRow<'_>) {
        let mut old_line = None;
        let mut new_line = None;
        let kind = match row {
            DiffRow::File { .. } => {
                self.files.push(self.targets.len());
                DiffRowKind::File
            }
            DiffRow::Meta { .. } => DiffRowKind::Metadata,
            DiffRow::Binary { .. } => DiffRowKind::Binary,
            DiffRow::NoNewline { .. } => DiffRowKind::NoNewline,
            DiffRow::Hunk { .. } => {
                self.hunks.push(self.targets.len());
                DiffRowKind::Hunk
            }
            DiffRow::Body {
                kind,
                old_no,
                new_no,
                ..
            } => {
                old_line = *old_no;
                new_line = *new_no;
                match kind {
                    ChangeKind::Addition => DiffRowKind::Addition,
                    ChangeKind::Deletion => DiffRowKind::Deletion,
                    ChangeKind::Context => DiffRowKind::Context,
                }
            }
        };
        self.targets.push(Target {
            kind,
            old_line,
            new_line,
        });
    }

    pub(super) fn pair(&mut self, old: Option<&DiffRow<'_>>, new: Option<&DiffRow<'_>>) {
        match (old, new) {
            (Some(DiffRow::Body { old_no, .. }), Some(DiffRow::Body { new_no, .. })) => {
                self.targets.push(Target {
                    kind: DiffRowKind::Replacement,
                    old_line: *old_no,
                    new_line: *new_no,
                });
            }
            (Some(row), None) | (None, Some(row)) => self.push(row),
            _ => unreachable!("split change must contain a body row"),
        }
    }
}

/// Owned styled lines and navigation targets for one patch at one inner
/// width. Scrolling neither reparses nor compares the source. Re-prepare
/// after changing the width, horizontal offset, theme or source.
#[derive(Debug)]
pub struct DiffDocument {
    width: u16,
    style: Style,
    lines: PreparedRows,
    index: Index,
}

impl Diff<'_> {
    /// Project the entire patch at the inner width. This uses the same
    /// syntax and layout options as the widget. Add any block outside
    /// the view and pass the vertical offset to [`DiffDocument::view`].
    /// Preparation allocates in proportion to the rendered patch.
    #[must_use]
    pub fn prepare(&self, width: u16) -> DiffDocument {
        let mut index = Index::default();
        let lines = self.project(width, 0..usize::MAX, Some(&mut index));
        debug_assert_eq!(lines.len(), index.targets.len());
        DiffDocument {
            width,
            style: self.style,
            lines: PreparedRows::new(lines),
            index,
        }
    }
}

impl DiffDocument {
    /// Inner width used for layout.
    #[must_use]
    pub fn width(&self) -> u16 {
        self.width
    }
    /// Resolved layout. Narrow split requests fall back to unified.
    #[must_use]
    pub fn layout(&self) -> DiffLayout {
        self.index.layout
    }
    /// Prepared display rows.
    #[must_use]
    pub fn lines(&self) -> &[Line<'static>] {
        self.lines.lines()
    }
    /// Total height, independent of the terminal coordinate range.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.lines.lines().len()
    }
    /// Sorted display rows of file labels. A binary-only patch or a
    /// fragment without a file header can have none.
    #[must_use]
    pub fn file_rows(&self) -> &[usize] {
        &self.index.files
    }
    /// Sorted display rows of hunk headers.
    #[must_use]
    pub fn hunk_rows(&self) -> &[usize] {
        &self.index.hunks
    }
    /// Header for the hunk containing this row, including its marker
    /// for a missing final newline. Metadata between hunks has no hunk.
    #[must_use]
    pub fn hunk_at(&self, row: usize) -> Option<usize> {
        match self.location(row)?.kind {
            DiffRowKind::Metadata | DiffRowKind::Binary | DiffRowKind::File => return None,
            _ => {}
        }
        let i = self.index.hunks.partition_point(|&x| x <= row);
        let hunk = *self.index.hunks.get(i.checked_sub(1)?)?;
        let headers = &self.index.files;
        let n = headers.partition_point(|&x| x <= row);
        (n == 0 || headers[n - 1] < hunk).then_some(hunk)
    }
    /// Get the target for an absolute display row, before side selection.
    #[must_use]
    pub fn location(&self, row: usize) -> Option<DiffLocation> {
        let Target {
            kind,
            old_line,
            new_line,
        } = *self.index.targets.get(row)?;
        Some(DiffLocation {
            row,
            kind,
            side: DiffSide::Full,
            old_line,
            new_line,
        })
    }
    /// Borrow a viewport. A smaller rectangle clips the prepared rows.
    #[must_use]
    pub fn view(&self, scroll: usize) -> DiffView<'_> {
        DiffView {
            doc: self,
            scroll,
            highlight: None,
        }
    }
}

/// A borrowed viewport with stable old/new line targets.
#[derive(Debug, Clone, Copy)]
pub struct DiffView<'a> {
    doc: &'a DiffDocument,
    scroll: usize,
    highlight: Option<(usize, Style)>,
}
impl DiffView<'_> {
    /// Paint a pane owned by this diff. This replaces its background
    /// up to the prepared width. Reuse one [`RowCache`] across frames.
    /// The selected row is painted over the cache and never baked into it.
    pub fn render_opaque(self, area: Rect, buf: &mut Buffer, cache: &RowCache) {
        let area = Rect {
            width: area.width.min(self.doc.width),
            ..area
        };
        let mut base = Cell::EMPTY;
        base.apply_style(self.doc.style);
        self.doc
            .lines
            .render_opaque(cache, self.scroll, area, buf, base);
        if let Some((index, style)) = self.highlight {
            if self.window(area).contains(&index) {
                let y = area.y.saturating_add((index - self.scroll) as u16);
                buf.set_style(Rect::new(area.x, y, area.width, 1), style);
            }
        }
    }

    /// Overlay a style on one absolute display row.
    #[must_use]
    pub fn highlight_row(mut self, row: usize, style: Style) -> Self {
        self.highlight = Some((row, style));
        self
    }
    /// Absolute rows that fit. Past the end the range is empty.
    #[must_use]
    pub fn window(&self, area: Rect) -> Range<usize> {
        let start = self.scroll.min(self.doc.row_count());
        let end = if area.is_empty() {
            start
        } else {
            self.scroll
                .saturating_add(usize::from(area.height))
                .min(self.doc.row_count())
        };
        start..end
    }
    /// Resolve a cell. Ignore space outside the prepared width, split
    /// dividers and missing counterparts in an unbalanced change.
    #[must_use]
    pub fn hit_test(&self, area: Rect, point: Position) -> Option<DiffLocation> {
        if !area.contains(point) {
            return None;
        }
        let x = point.x - area.x;
        if x >= self.doc.width {
            return None;
        }
        let row = self.scroll.checked_add(usize::from(point.y - area.y))?;
        let mut target = self.doc.location(row)?;
        if self.doc.layout() == DiffLayout::Split
            && matches!(
                target.kind,
                DiffRowKind::Addition
                    | DiffRowKind::Deletion
                    | DiffRowKind::Replacement
                    | DiffRowKind::Context
            )
        {
            let divider = (self.doc.width - 1) / 2;
            if x < divider && target.kind != DiffRowKind::Addition {
                target.side = DiffSide::Old;
                target.new_line = None;
            } else if x > divider && target.kind != DiffRowKind::Deletion {
                target.side = DiffSide::New;
                target.old_line = None;
            } else {
                return None;
            }
        }
        Some(target)
    }
}

impl Widget for DiffView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = area.width.min(self.doc.width);
        if width == 0 || area.height == 0 {
            return;
        }
        buf.set_style(Rect { width, ..area }, self.doc.style);
        for (i, index) in self.window(area).enumerate() {
            let row = Rect::new(area.x, area.y.saturating_add(i as u16), width, 1);
            self.doc.lines()[index].render_with_style(row, buf, self.doc.style);
            if let Some((selected, style)) = self.highlight {
                if index == selected {
                    buf.set_style(row, style);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
