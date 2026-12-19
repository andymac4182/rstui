//! A viewport onto the prepared heading index.

use super::{Heading, MarkdownDocument};
use rstui_core::{Buffer, Modifier, Position, Rect, Style, Widget};
use std::collections::VecDeque;

/// A position in a specific revision of a document. Persist these integers
/// alongside the Markdown source. Rebuild the layout at the reader's width.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DocumentPosition {
    /// First byte of the top-level block in the source.
    pub byte: usize,
    /// Wrapped row within this block, including its trailing spacer.
    pub offset: usize,
}

impl MarkdownDocument {
    /// Convert a display row to a bookmark. Out-of-range rows clamp to EOF.
    #[must_use]
    pub fn position(&self, row: usize) -> DocumentPosition {
        let row = row.min(self.line_count().saturating_sub(1));
        let n = self.blocks().partition_point(|b| b.rows.start <= row);
        n.checked_sub(1)
            .map(|i| {
                let block = &self.blocks()[i];
                DocumentPosition {
                    byte: block.source.start,
                    offset: row - block.rows.start,
                }
            })
            .unwrap_or_default()
    }

    /// Resolve a bookmark after reflow. If a paragraph now takes fewer
    /// rows, stay in that paragraph or its spacer.
    #[must_use]
    pub fn resolve(&self, position: DocumentPosition) -> usize {
        let n = self
            .blocks()
            .partition_point(|b| b.source.start <= position.byte);
        let Some(i) = n.checked_sub(1) else { return 0 };
        let end = self
            .blocks()
            .get(n)
            .map_or(self.line_count(), |b| b.rows.start);
        self.blocks()[i]
            .rows
            .start
            .saturating_add(position.offset)
            .min(end.saturating_sub(1))
    }

    /// Index of the last heading that has scrolled to the top of the view.
    #[must_use]
    pub fn heading_index_at(&self, row: usize) -> Option<usize> {
        self.headings()
            .partition_point(|h| h.row <= row)
            .checked_sub(1)
    }
}

/// Bounded back/forward history for one document revision. Keep this in
/// the reducer across reflows. Ordinary scrolling doesn't push entries.
#[derive(Debug)]
pub struct DocumentCursor {
    position: DocumentPosition,
    past: VecDeque<DocumentPosition>,
    future: VecDeque<DocumentPosition>,
    limit: usize,
}

impl Default for DocumentCursor {
    fn default() -> Self {
        Self::new(64)
    }
}
impl DocumentCursor {
    /// Reserve the full history capacity up front. Zero disables history.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            position: DocumentPosition::default(),
            past: VecDeque::with_capacity(limit),
            future: VecDeque::with_capacity(limit),
            limit,
        }
    }
    /// Get the current bookmark for persistence.
    #[must_use]
    pub fn position(&self) -> DocumentPosition {
        self.position
    }
    /// Set a saved position and forget history from the previous session.
    pub fn restore(&mut self, position: DocumentPosition) {
        self.position = position;
        self.past.clear();
        self.future.clear();
    }
    /// Read the row at the current layout width.
    #[must_use]
    pub fn row(&self, doc: &MarkdownDocument) -> usize {
        doc.resolve(self.position)
    }
    /// Scroll to an absolute row. This preserves the back/forward stack.
    pub fn scroll(&mut self, doc: &MarkdownDocument, row: usize) {
        self.position = doc.position(row);
    }
    /// Jump to a row, remembering the previous position unless unchanged.
    pub fn jump(&mut self, doc: &MarkdownDocument, row: usize) -> bool {
        if doc.line_count() == 0 || row >= doc.line_count() || self.row(doc) == row {
            return false;
        }
        if self.limit > 0 {
            if self.past.len() == self.limit {
                self.past.pop_front();
            }
            self.past.push_back(self.position);
        }
        self.future.clear();
        self.scroll(doc, row);
        true
    }
    /// Follow a local fragment. External links are left to the application.
    pub fn follow(&mut self, doc: &MarkdownDocument, href: &str) -> bool {
        href.starts_with('#') && doc.anchor(href).is_some_and(|row| self.jump(doc, row))
    }
    /// Return from a jump and allow forward navigation.
    pub fn back(&mut self) -> bool {
        let Some(position) = self.past.pop_back() else {
            return false;
        };
        self.future
            .push_back(std::mem::replace(&mut self.position, position));
        true
    }
    /// Revisit the most recently undone jump.
    pub fn forward(&mut self) -> bool {
        let Some(position) = self.future.pop_back() else {
            return false;
        };
        self.past
            .push_back(std::mem::replace(&mut self.position, position));
        true
    }
}

/// Scrollable table of contents. Selection follows the reader's top row
/// unless the reducer chooses a heading explicitly. Both drawing and clicks
/// operate directly on the visible slice of the prepared index.
#[derive(Debug, Clone, Copy)]
pub struct DocumentOutline<'a> {
    headings: &'a [Heading],
    selected: Option<usize>,
    top: Option<usize>,
    normal: Style,
    active: Style,
    indent: u16,
}

impl<'a> DocumentOutline<'a> {
    /// Start at the first heading.
    #[must_use]
    pub fn new(document: &'a MarkdownDocument) -> Self {
        Self {
            headings: document.headings(),
            selected: None,
            top: None,
            normal: Style::new(),
            active: Style::new().add_modifier(Modifier::REVERSED),
            indent: 2,
        }
    }
    /// Highlight the last heading at or above a document row.
    #[must_use]
    pub fn follow(mut self, row: usize) -> Self {
        self.selected = self
            .headings
            .partition_point(|h| h.row <= row)
            .checked_sub(1);
        self
    }
    /// Select a heading by index. A missing heading clears selection.
    #[must_use]
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index.filter(|&n| n < self.headings.len());
        self
    }
    /// Set the first outline index manually, disabling auto-centering.
    #[must_use]
    pub fn scroll(mut self, top: usize) -> Self {
        self.top = Some(top);
        self
    }
    /// Set the normal style and selected-row patch.
    #[must_use]
    pub fn styles(mut self, normal: Style, active: Style) -> Self {
        self.normal = normal;
        self.active = active;
        self
    }
    /// Horizontal cells per nesting level.
    #[must_use]
    pub fn indent(mut self, cells: u16) -> Self {
        self.indent = cells;
        self
    }
    /// First visible index, clamped at the last page.
    #[must_use]
    pub fn first(self, height: u16) -> usize {
        let h = usize::from(height);
        self.top
            .unwrap_or_else(|| self.selected.unwrap_or(0).saturating_sub(h / 2))
            .min(self.headings.len().saturating_sub(h))
    }
    /// Resolve a click to its zero-based heading index.
    #[must_use]
    pub fn hit_test(self, area: Rect, pos: Position) -> Option<usize> {
        if !area.contains(pos) {
            return None;
        }
        let i = self.first(area.height) + usize::from(pos.y - area.y);
        (i < self.headings.len()).then_some(i)
    }
}

impl Widget for DocumentOutline<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let top = self.first(area.height);
        for y in clip.y..clip.bottom() {
            let i = top + usize::from(y - area.y);
            let Some(h) = self.headings.get(i) else { break };
            let chosen = self.selected == Some(i);
            let style = if chosen {
                self.normal.patch(self.active)
            } else {
                self.normal
            };
            let pad = self
                .indent
                .saturating_mul(u16::from(h.level - 1))
                .min(area.width - 1);
            let mut start = area.x.saturating_add(pad);
            let marker = area.width.saturating_sub(pad) >= 3;
            if marker {
                start = start.saturating_add(2)
            }
            let mut chars = h
                .title
                .chars()
                .skip(usize::from(clip.x.saturating_sub(start)));
            for (x, c) in (clip.x..clip.right()).zip(buf.row_slice_mut(y, clip.x..clip.right())) {
                c.symbol = if x >= start {
                    chars.next().unwrap_or(' ')
                } else if marker && chosen && x == start - 2 {
                    '›'
                } else {
                    ' '
                };
                c.apply_style(style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentKind, Markdown, TextMark, TextMarks};
    use rstui_core::Color;

    #[test]
    fn original_byte_ranges_survive_references_and_crlf() {
        let input = "[ref]: https://example.org/\r\n\r\n# café\r\n\r\nA [ref] and a long line.\r\n\r\n> ## nested\r\n> next\r\n\r\n- a\r\n- b\r\n\r\n```rust\r\nx\r\n```\r\n";
        for width in [1, 3, 12, 400] {
            let doc = Markdown::new(input).prepare(width);
            assert_eq!(doc.blocks().len(), 5);
            let source = doc
                .blocks()
                .iter()
                .map(|b| &input[b.source.clone()])
                .collect::<Vec<_>>();
            assert_eq!(
                source,
                [
                    "# café",
                    "A [ref] and a long line.",
                    "> ## nested\r\n> next",
                    "- a\r\n- b",
                    "```rust\r\nx\r\n```"
                ]
            );
            assert_eq!(doc.blocks()[2].kind, DocumentKind::Quote);
            assert_eq!(doc.blocks()[4].kind, DocumentKind::Code);
            for b in doc.blocks() {
                for row in b.rows.clone() {
                    assert_eq!(doc.block_at(row), Some(b));
                }
            }
            for row in 0..doc.line_count() {
                assert_eq!(doc.resolve(doc.position(row)), row);
            }
            assert!(doc.block_at(usize::MAX).is_none());
        }
        let empty = Markdown::new(input).prepare(0);
        assert_eq!(empty.position(5), DocumentPosition::default());
        assert_eq!(
            empty.resolve(DocumentPosition {
                byte: usize::MAX,
                offset: usize::MAX
            }),
            0
        );
    }
    #[test]
    fn jumps_keep_blocks_on_reflow_and_drop_abandoned_history() {
        let text = "# Alpha\n\nA paragraph that reflows over several lines when the width is small.\n\n# Beta\n\n# Gamma\n\n# Delta";
        let a = Markdown::new(text).prepare(6);
        let b = Markdown::new(text).prepare(80);
        let mut c = DocumentCursor::new(2);
        c.scroll(&a, 2);
        assert!(!c.follow(&a, "beta"));
        assert!(!c.follow(&a, "#missing"));
        assert!(c.follow(&a, "#beta"));
        assert_eq!(c.row(&b), b.anchor("#beta").unwrap());
        assert!(c.follow(&b, "#gamma"));
        assert!(c.follow(&a, "#delta"));
        assert!(c.back());
        assert!(c.back());
        assert!(!c.back());
        assert_eq!(c.row(&b), b.anchor("#beta").unwrap());
        assert!(c.forward());
        assert_eq!(c.row(&a), a.anchor("gamma").unwrap());
        assert!(c.jump(&a, 0));
        assert!(!c.forward());
        c.restore(b.position(usize::MAX));
        assert!(!c.back());
        assert_eq!(c.row(&a), a.anchor("delta").unwrap());
        let mut none = DocumentCursor::new(0);
        assert!(none.jump(&b, 1));
        assert!(!none.back());
    }

    #[test]
    fn pointer_follows_selection_and_render_clips_to_buffer() {
        let doc = Markdown::new("# Top\n## Deux\n### λambda\n# Last").prepare(40);
        let view = DocumentOutline::new(&doc).follow(doc.anchor("λambda").unwrap());
        let area = Rect::new(2, 5, 14, 3);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        assert_eq!(view.hit_test(area, Position::new(2, 6)), Some(2));
        assert!(view.hit_test(area, Position::new(2, 8)).is_none());
        assert_eq!(buf.get(Position::new(8, 6)).unwrap().symbol, 'λ');
        assert!(
            buf.get(Position::new(8, 6))
                .unwrap()
                .modifier
                .contains(Modifier::REVERSED)
        );
        let tiny = Rect::new(8, 6, 1, 1);
        let mut cropped = Buffer::empty(tiny);
        view.render(area, &mut cropped);
        assert_eq!(buf.get(tiny.position()), cropped.get(tiny.position()));
        view.indent(u16::MAX)
            .selected(Some(2))
            .render(tiny, &mut cropped);
        assert_eq!(cropped.get(tiny.position()).unwrap().symbol, 'λ');
        assert_eq!(view.scroll(usize::MAX).first(1), 3);
        let mut large = Buffer::empty(Rect::new(0, 0, 10, 10));
        view.render(Rect::ZERO, &mut large);
        assert_eq!(view.hit_test(large.area(), Position::new(0, 4)), None);
        let marks = TextMarks::new(vec![TextMark::new(2, 0..2, Style::new().bg(Color::Red))]);
        doc.view(2).marks(&marks).render(area, &mut buf);
        assert_eq!(buf.get(area.position()).unwrap().bg, Color::Red);
        assert_eq!(buf.get(Position::new(4, 5)).unwrap().bg, Color::Reset);
    }
}
