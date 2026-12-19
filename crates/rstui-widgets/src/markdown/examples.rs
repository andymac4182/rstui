//! Switch among prepared examples, with one shared layout and link index.
//!
//! ```
//! use rstui_widgets::{ExampleMode,Markdown};
//! let group=Markdown::new("## Read\n\nUse a reader.\n\n## Write\n\nUse a writer.")
//!     .prepare_examples(40, ExampleMode::Sections);
//! assert_eq!(group.len(),2);
//! assert_eq!(group.title(1),Some("Write"));
//! ```

use super::{DocumentKind, DocumentTask, Markdown, MarkdownDocument, fence_open};
use crate::Tabs;
use rstui_core::{Buffer, Line, Modifier, Position, Rect, Style, Widget};
use std::ops::Range;

/// What starts a new example panel. Pass the body of one example group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExampleMode {
    /// Sections at the shallowest top-level heading depth.
    Sections,
    /// Sections starting at a specific level. Deeper headings stay in the panel.
    Level(u8),
    /// One panel per top-level code fence. Use a `file=` or `title=`
    /// attribute for its tab, falling back to the language or “Code”.
    Files,
}

/// The prepared group and a prefix index over the widths of its labels.
/// Rebuild after changing the source, theme or wrap width.
#[derive(Debug)]
pub struct MarkdownExamples {
    doc: MarkdownDocument,
    labels: Vec<Line<'static>>,
    starts: Vec<usize>,
    ranges: Vec<Range<usize>>,
}

fn caption(info: &str) -> &str {
    let mut rest = info.trim();
    let mut fallback = None;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let (name, tail) = rest.split_at(end);
        if let Some(value) = tail.strip_prefix('=') {
            let (raw, next) = match value.chars().next() {
                Some(q @ ('\'' | '"')) => {
                    let value = &value[1..];
                    value.split_once(q).unwrap_or((value, ""))
                }
                _ => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
            };
            if matches!(name, "file" | "title") && !raw.is_empty() {
                return raw;
            }
            rest = next.trim_start();
        } else {
            if !name.is_empty() {
                fallback.get_or_insert(name);
            }
            rest = tail.trim_start();
        }
    }
    fallback.unwrap_or("Code")
}

impl Markdown<'_> {
    /// Prepare all panels and keep the same document-wide link identities
    /// when switching examples. The source may include nested lists,
    /// callouts and literal heading markers inside code fences.
    #[must_use]
    pub fn prepare_examples(&self, width: u16, mode: ExampleMode) -> MarkdownExamples {
        let doc = self.prepare(width);
        let level = match mode {
            ExampleMode::Sections => doc
                .blocks()
                .iter()
                .filter_map(|b| match b.kind {
                    DocumentKind::Heading(n) => Some(n),
                    _ => None,
                })
                .min(),
            ExampleMode::Level(n) => Some(n),
            ExampleMode::Files => None,
        };
        let mut labels = Vec::new();
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut starts = vec![0usize];
        let mut active = false;
        for block in doc.blocks() {
            let (title, rows) = match block.kind {
                DocumentKind::Heading(n) if level == Some(n) => {
                    let Some(h) = doc.heading_at(block.rows.start) else {
                        continue;
                    };
                    active = true;
                    (h.title.as_str(), block.rows.end..block.rows.end)
                }
                DocumentKind::Code if mode == ExampleMode::Files => {
                    let Some((_, info)) = self.source[block.source.clone()]
                        .lines()
                        .next()
                        .and_then(|s| fence_open(s.trim_start()))
                    else {
                        continue;
                    };
                    (caption(info), block.rows.clone())
                }
                _ => {
                    if let Some(n) = level {
                        if matches!(block.kind,DocumentKind::Heading(h) if h<n) {
                            active = false;
                        }
                        if !active {
                            continue;
                        }
                        if let Some(panel) = ranges.last_mut() {
                            if panel.start == panel.end {
                                panel.start = block.rows.start;
                            }
                            panel.end = block.rows.end;
                        }
                    }
                    continue;
                }
            };
            let label = if title.is_empty() { "Section" } else { title };
            let line = Line::from(label.to_owned());
            let next = starts
                .last()
                .copied()
                .unwrap()
                .saturating_add(line.width().saturating_add(3));
            starts.push(next);
            ranges.push(rows);
            labels.push(line);
        }
        MarkdownExamples {
            doc,
            labels,
            starts,
            ranges,
        }
    }
}

impl MarkdownExamples {
    /// Number of panels.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ranges.len()
    }
    /// Whether the selected grouping found no matching blocks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
    /// Full source index and link registry.
    #[must_use]
    pub fn document(&self) -> &MarkdownDocument {
        &self.doc
    }
    /// Label at an index.
    #[must_use]
    pub fn title(&self, index: usize) -> Option<&str> {
        self.labels
            .get(index)?
            .spans
            .first()
            .map(|s| s.content.as_ref())
    }
    /// Range in the underlying document, excluding the heading tab itself.
    #[must_use]
    pub fn rows(&self, index: usize) -> Option<Range<usize>> {
        self.ranges.get(index).cloned()
    }
    /// Borrow one example, clamping selection at the final tab.
    #[must_use]
    pub fn view(&self, selected: usize) -> ExampleTabs<'_> {
        ExampleTabs {
            group: self,
            selected: selected.min(self.len().saturating_sub(1)),
            scroll: 0,
            active: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
}

/// Target in a prepared group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExampleHit {
    /// Index in [`MarkdownExamples`].
    Tab(usize),
    /// Index in the document's link registry.
    Link(usize),
    /// A task in the visible panel.
    Task(DocumentTask),
}

/// An allocation-free tab bar and a scrolled example panel.
#[derive(Debug, Clone, Copy)]
pub struct ExampleTabs<'a> {
    group: &'a MarkdownExamples,
    selected: usize,
    scroll: usize,
    active: Style,
}
impl<'a> ExampleTabs<'a> {
    /// Vertical offset relative to this panel.
    #[must_use]
    pub fn scroll(mut self, rows: usize) -> Self {
        self.scroll = rows;
        self
    }
    /// Patch the active label.
    #[must_use]
    pub fn highlight_style(mut self, style: Style) -> Self {
        self.active = style;
        self
    }

    fn bar(self, width: u16) -> (usize, Tabs<'a>) {
        let end = self.group.starts[self.selected + 1] - 1;
        let left = end.saturating_sub(usize::from(width));
        let first = self
            .group
            .starts
            .partition_point(|&x| x < left)
            .min(self.selected);
        let tabs = Tabs::from_slice(&self.group.labels[first..])
            .selected(Some(self.selected - first))
            .highlight_style(self.active);
        (first, tabs)
    }
    /// Visible content rectangle and first document row for custom overlays.
    #[must_use]
    pub fn body(self, area: Rect) -> Option<(Rect, usize)> {
        let range = self.group.rows(self.selected)?;
        let row = range.start.saturating_add(self.scroll).min(range.end);
        let h = usize::from(area.height.saturating_sub(1)).min(range.end - row);
        (h > 0 && area.width > 0).then(|| {
            (
                Rect::new(area.x, area.y.saturating_add(1), area.width, h as u16),
                row,
            )
        })
    }
    /// Test the exact visible tabs, task markers and link regions.
    #[must_use]
    pub fn hit_test(self, area: Rect, pos: Position) -> Option<ExampleHit> {
        if self.group.is_empty() || !area.contains(pos) {
            return None;
        }
        if pos.y == area.y {
            let (first, tabs) = self.bar(area.width);
            return tabs.tab_at(area, pos).map(|i| ExampleHit::Tab(i + first));
        }
        let (body, row) = self.body(area)?;
        let doc = &self.group.doc;
        doc.task_at(pos, body, row)
            .map(ExampleHit::Task)
            .or_else(|| doc.link_at(pos, body, row).map(ExampleHit::Link))
    }
}
impl Widget for ExampleTabs<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if self.group.is_empty() || area.is_empty() {
            return;
        }
        self.bar(area.width)
            .1
            .render(Rect::new(area.x, area.y, area.width, 1), buf);
        if let Some((body, row)) = self.body(area) {
            self.group.doc.view(row).render(body, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_clipping_links_and_reversed_click_lookup() {
        let md = Markdown::new(
            "# Intro\n\n## α\n\n- [ ] Task\n\n## β\n\n[Link](url)\n\n### Details\n\nMore\n\n# Unrelated\n\nBody",
        );
        let group = md.prepare_examples(20, ExampleMode::Level(2));
        assert_eq!(group.len(), 2);
        assert_eq!(group.title(0), Some("α"));
        let area = Rect::new(2, 1, 20, 12);
        let mut b = Buffer::empty(area);
        let mut first = group.view(0);
        first.render(area, &mut b);
        assert!(matches!(
            first.hit_test(area, Position::new(2, 2)),
            Some(ExampleHit::Task(_))
        ));
        assert!(first.hit_test(area, Position::new(5, 1)).is_none());
        assert_eq!(
            first.hit_test(area, Position::new(7, 1)),
            Some(ExampleHit::Tab(1))
        );
        assert_eq!(first.body(area).unwrap().0.height, 1);
        assert_eq!(b.get(Position::new(2, 3)).unwrap().symbol, ' ');
        first = group.view(usize::MAX);
        b.reset();
        first.render(area, &mut b);
        assert_eq!(
            first.hit_test(area, Position::new(2, 2)),
            Some(ExampleHit::Link(0))
        );
        assert_eq!(first.body(area).unwrap().0.height, 5);
        assert!(first.scroll(usize::MAX).body(area).is_none());
        assert_eq!(
            first.hit_test(Rect::new(0, 0, 1, 1), Position::ORIGIN),
            Some(ExampleHit::Tab(1))
        );
        assert!(!b.cells().iter().any(|c| c.symbol == 'U'));
    }

    #[test]
    fn filenames_respect_quotes_and_code_is_not_a_section() {
        let md = Markdown::new(
            "```rs file=\"a b.rs\"\n# heading\n```\n\n~~~css title=styles.css\nbody{}\n~~~\n\n```\ntext\n```",
        );
        let files = md.prepare_examples(32, ExampleMode::Files);
        assert_eq!(files.title(0), Some("a b.rs"));
        assert_eq!(files.title(1), Some("styles.css"));
        assert_eq!(files.title(2), Some("Code"));
        assert!(files.title(3).is_none());
        let empty = md.prepare_examples(32, ExampleMode::Sections);
        assert!(empty.is_empty());
        let mut b = Buffer::empty(Rect::new(5, 5, 1, 1));
        empty.view(0).render(b.area(), &mut b);
        assert_eq!(empty.view(0).hit_test(b.area(), b.area().position()), None);
        assert!(md.prepare_examples(0, ExampleMode::Files).is_empty());
        assert_eq!(
            caption("json highlighted file='config.json'"),
            "config.json"
        );
    }

    #[test]
    fn long_titles_clip_clicks_consistently() {
        let text = format!("# {}\n\n# Short", "x".repeat(65537));
        let group = Markdown::new(text).prepare_examples(50, ExampleMode::Sections);
        let area = Rect::new(1, 1, 25, 4);
        assert_eq!(
            group.view(0).hit_test(area, Position::new(12, 1)),
            Some(ExampleHit::Tab(0))
        );
        assert_eq!(
            group.view(1).hit_test(area, Position::new(2, 1)),
            Some(ExampleHit::Tab(1))
        );
    }
}
