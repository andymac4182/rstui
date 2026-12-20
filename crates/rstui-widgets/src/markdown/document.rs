//! Prepared document navigation. Geometry is captured by the same layout
//! pass that wraps the text, including quote, list and table prefixes.

use super::{Callout, DocumentTask, Inline, LinkRegion, Markdown};
use crate::{Link, TextMarks};
use rstui_core::{Buffer, Cell, Line, Position, PreparedRows, Rect, RowCache, Style, Widget};
use std::{collections::HashMap, ops::Range};

/// Category of a top-level block in the source and display indexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    /// ATX or setext heading.
    Heading(u8),
    /// A run of prose.
    Paragraph,
    /// Indented or fenced code, including diagram fences.
    Code,
    /// Quotation including nested contents.
    Quote,
    /// A highlighted quote with a category and title.
    Callout(Callout),
    /// A named footnote definition.
    Footnote,
    /// Ordered or unordered list including items and nested contents.
    List,
    /// Header, separator and body.
    Table,
    /// Horizontal rule.
    Rule,
}

/// Half-open locations of one top-level block. The source range excludes
/// trailing line endings and preserves the original UTF-8 and CRLF bytes.
/// Row ranges exclude inter-block spacers. An empty fence can have no rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentBlock {
    /// Block shape.
    pub kind: DocumentKind,
    /// Byte offsets into the original Markdown.
    pub source: Range<usize>,
    /// Zero-based visual rows at this width.
    pub rows: Range<usize>,
}

pub(super) struct SourceIndex<'a> {
    lines: Vec<Range<usize>>,
    target: &'a mut Vec<DocumentBlock>,
    start: usize,
}

impl<'a> SourceIndex<'a> {
    pub(super) fn new(source: &str, nav: &'a mut Navigation) -> Self {
        let mut index = 0;
        let lines = source
            .split('\n')
            .map(|line| {
                let start = index;
                index += line.len() + 1;
                start..start + line.trim_end_matches('\r').len()
            })
            .collect();
        Self {
            lines,
            target: &mut nav.blocks,
            start: 0,
        }
    }
    // Reference definitions and metadata leave blank placeholder lines so
    // these line numbers always refer back to the unmodified input.
    pub(super) fn boundary(&mut self, parsed: &mut [super::MdBlock], lines: &[&str], next: usize) {
        use super::MdBlock as Md;
        if let Some(block) = parsed.get_mut(self.target.len()) {
            let kind = match block {
                Md::Heading { level, .. } => DocumentKind::Heading(*level),
                Md::Paragraph(_) => DocumentKind::Paragraph,
                Md::Code { .. } => DocumentKind::Code,
                Md::Quote(Some(category), _) => DocumentKind::Callout(*category),
                Md::Quote(None, _) => DocumentKind::Quote,
                Md::Footnote { .. } => DocumentKind::Footnote,
                Md::List { items, .. } => {
                    for item in items {
                        if let Some(task) = &mut item.task {
                            task.byte = Some(self.lines[task.line].start + task.column);
                        }
                    }
                    DocumentKind::List
                }
                Md::Table { .. } => DocumentKind::Table,
                Md::Rule => DocumentKind::Rule,
            };
            let mut end = next;
            while end > self.start + 1 && lines[end - 1].trim().is_empty() {
                end -= 1;
            }
            self.target.push(DocumentBlock {
                kind,
                source: self.lines[self.start].start..self.lines[end - 1].end,
                rows: 0..0,
            });
        }
        self.start = next;
    }
}

/// One heading in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// Heading depth from one to six.
    pub level: u8,
    /// Displayed text with inline markup resolved.
    pub title: String,
    /// Unique fragment without the leading hash. Stable across reflow.
    pub id: String,
    /// Zero-based first display row after wrapping.
    pub row: usize,
    next_suffix: usize,
}

#[derive(Debug)]
struct Run {
    row: usize,
    x: u16,
    width: u16,
    index: usize,
}

/// Owned, precomputed Markdown rows, outline and link positions. Build
/// through [`Markdown::prepare`] after source, width or theme changes.
/// Rendering, hit testing and fragment lookup borrow this index.
///
/// ```
/// use rstui_widgets::Markdown;
/// use rstui_core::{Position, Rect};
/// let doc = Markdown::new("# Start\n\n[Read](#notes)\n\n## Notes").prepare(40);
/// let index = doc.link_at(Position::new(0,2), Rect::new(0,0,40,4), 0).unwrap();
/// assert_eq!(doc.anchor(doc.links()[index].href.as_ref()), Some(4));
/// ```
#[derive(Debug)]
pub struct MarkdownDocument {
    width: u16,
    style: Style,
    rows: PreparedRows,
    links: LinkIndex,
    navigation: Navigation,
}

#[derive(Debug, Default)]
pub(super) struct Navigation {
    pub(super) blocks: Vec<DocumentBlock>,
    pub(super) tasks: Vec<DocumentTask>,
    pub(super) footnotes: HashMap<String, usize>,
    headings: Vec<Heading>,
    ids: HashMap<String, usize>,
}

/// Geometry shared by the render cache and explicit prepared documents.
/// Ordinary scrolling only needs these runs, not headings or source maps.
#[derive(Debug, Default)]
pub(crate) struct LinkIndex {
    pub(super) registry: Vec<Link<'static>>,
    runs: Vec<Run>,
}

impl Navigation {
    pub(super) fn heading(&mut self, level: u8, text: &Inline, row: usize) {
        let title: String = text.spans.iter().map(|s| s.content.as_ref()).collect();
        let mut base = String::new();
        let mut space = false;
        for c in title.chars() {
            if c.is_whitespace() {
                space = !base.is_empty();
            } else if c.is_alphanumeric() || matches!(c, '-' | '_') {
                if space {
                    base.push('-');
                    space = false;
                }
                base.extend(c.to_lowercase());
            }
        }
        if base.is_empty() {
            base.push_str("section");
        }
        // Save the next available suffix on the first occurrence. Duplicate
        // titles stay linear even when a natural heading uses the same suffix.
        let id = if let Some(&first) = self.ids.get(&base) {
            let mut suffix = self.headings[first].next_suffix;
            let unique = loop {
                let candidate = format!("{base}-{suffix}");
                suffix += 1;
                if !self.ids.contains_key(&candidate) {
                    break candidate;
                }
            };
            self.headings[first].next_suffix = suffix;
            unique
        } else {
            base
        };
        self.ids.insert(id.clone(), self.headings.len());
        self.headings.push(Heading {
            level,
            title,
            id,
            row,
            next_suffix: 1,
        });
    }
}

impl LinkIndex {
    pub(super) fn link_regions(
        &self,
        area: Rect,
        scroll: usize,
    ) -> impl Iterator<Item = LinkRegion> + '_ {
        let runs = &self.runs;
        let first = runs.partition_point(|r| r.row < scroll);
        let end = scroll.saturating_add(usize::from(area.height));
        runs[first..]
            .iter()
            .take_while(move |r| r.row < end)
            .filter_map(move |r| {
                let width = area.width.saturating_sub(r.x).min(r.width);
                if width == 0 {
                    return None;
                }
                let rect = Rect::new(
                    area.x.saturating_add(r.x),
                    area.y.saturating_add((r.row - scroll) as u16),
                    width,
                    1,
                );
                (!rect.is_empty()).then_some(LinkRegion {
                    index: r.index,
                    rect,
                })
            })
    }
    pub(super) fn link_at(&self, point: Position, area: Rect, scroll: usize) -> Option<usize> {
        if !area.contains(point) {
            return None;
        }
        let row = scroll.checked_add(usize::from(point.y - area.y))?;
        let x = point.x - area.x;
        let runs = &self.runs;
        let start = runs.partition_point(|r| r.row < row);
        runs[start..]
            .iter()
            .take_while(|r| r.row == row)
            .find(|r| x >= r.x && x - r.x < r.width)
            .map(|r| r.index)
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub(crate) fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.runs.capacity() * size_of::<Run>()
            + self.registry.capacity() * size_of::<Link<'static>>()
            + self
                .registry
                .iter()
                .map(|link| link.label.len() + link.href.len())
                .sum::<usize>()
    }

    pub(super) fn include(&mut self, text: &Inline, from: Range<usize>, row: usize, x: usize) {
        let first = text
            .links
            .partition_point(|link| link.cells.end <= from.start);
        for link in &text.links[first..] {
            if link.cells.start >= from.end {
                break;
            }
            let start = from.start.max(link.cells.start);
            let end = from.end.min(link.cells.end);
            if end > start && x + start - from.start < usize::from(u16::MAX) {
                self.runs.push(Run {
                    row,
                    x: (x + start - from.start) as u16,
                    width: (end - start) as u16,
                    index: link.index,
                });
            }
        }
    }
}

impl Markdown<'_> {
    /// Parse and lay out once for a fixed inner width. This explicit
    /// document owns its lines independently of any render cache. Apply
    /// framing outside the view and pass its inner area for hit tests.
    #[must_use]
    pub fn prepare(&self, width: u16) -> MarkdownDocument {
        let mut navigation = Navigation::default();
        let mut links = LinkIndex::default();
        let rows = self.layout(width, Some(&mut links), Some(&mut navigation));
        MarkdownDocument {
            width,
            style: self.style,
            rows: PreparedRows::new(rows),
            links,
            navigation,
        }
    }
}

impl MarkdownDocument {
    /// The width used for wrapping.
    #[must_use]
    pub fn width(&self) -> u16 {
        self.width
    }
    /// Display rows at the prepared width.
    #[must_use]
    pub fn lines(&self) -> &[Line<'static>] {
        self.rows.lines()
    }
    /// Height without terminal coordinate truncation.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.rows.lines().len()
    }
    /// All top-level blocks with source and row ranges in reading order.
    #[must_use]
    pub fn blocks(&self) -> &[DocumentBlock] {
        &self.navigation.blocks
    }
    /// Look up a rendered block by row. A spacer has no owning block.
    #[must_use]
    pub fn block_at(&self, row: usize) -> Option<&DocumentBlock> {
        let i = self.blocks().partition_point(|b| b.rows.end <= row);
        self.blocks().get(i).filter(|b| b.rows.contains(&row))
    }
    /// Heading outline in display order.
    #[must_use]
    pub fn headings(&self) -> &[Heading] {
        &self.navigation.headings
    }
    /// Lookup by the heading's unique ID, optionally prefixed with a hash.
    #[must_use]
    pub fn anchor(&self, fragment: &str) -> Option<usize> {
        let id = fragment.strip_prefix('#').unwrap_or(fragment);
        if let Some(key) = id.strip_prefix("fn:") {
            return self.footnote(key);
        }
        self.navigation.ids.get(id).map(|&i| self.headings()[i].row)
    }
    /// Look up a normalized footnote key, without the caret.
    #[must_use]
    pub fn footnote(&self, key: &str) -> Option<usize> {
        self.navigation.footnotes.get(key).copied()
    }
    /// Checkboxes in reading order, including nested display-only tasks.
    #[must_use]
    pub fn tasks(&self) -> &[DocumentTask] {
        &self.navigation.tasks
    }
    /// Hit-test a checkbox cell in the same viewport as [`Self::view`].
    #[must_use]
    pub fn task_at(&self, point: Position, area: Rect, scroll: usize) -> Option<DocumentTask> {
        if !area.contains(point) {
            return None;
        }
        let row = scroll.checked_add(usize::from(point.y - area.y))?;
        let start = self.tasks().partition_point(|m| m.row < row);
        self.tasks()[start..]
            .iter()
            .take_while(|m| m.row == row)
            .find(|m| m.column == usize::from(point.x - area.x))
            .copied()
    }
    /// Last heading at or above this row, for a sticky outline selection.
    #[must_use]
    pub fn heading_at(&self, row: usize) -> Option<&Heading> {
        self.heading_index_at(row).map(|i| &self.headings()[i])
    }
    /// Link registry in reading order, including clipped labels.
    #[must_use]
    pub fn links(&self) -> &[Link<'static>] {
        &self.links.registry
    }
    /// First link with a visible run on or after a row, including a link
    /// wrapped from the preceding row.
    #[must_use]
    pub fn first_link_at_or_after(&self, row: usize) -> Option<usize> {
        let runs = &self.links.runs;
        runs.get(runs.partition_point(|r| r.row < row))
            .map(|r| r.index)
    }
    /// First visible document row of a link, if any cells survived wrapping.
    #[must_use]
    pub fn link_row(&self, index: usize) -> Option<usize> {
        let runs = &self.links.runs;
        let i = runs.partition_point(|r| r.index < index);
        runs.get(i).filter(|r| r.index == index).map(|r| r.row)
    }
    /// Only the runs intersecting this inner viewport. Regions are in
    /// absolute screen coordinates, with the same scroll as [`Self::view`].
    pub fn link_regions(&self, area: Rect, scroll: usize) -> impl Iterator<Item = LinkRegion> + '_ {
        self.links.link_regions(area, scroll)
    }
    /// Resolve a click in logarithmic time plus the links on the clicked row.
    #[must_use]
    pub fn link_at(&self, point: Position, area: Rect, scroll: usize) -> Option<usize> {
        self.links.link_at(point, area, scroll)
    }
    /// Borrow visible rows from `scroll`. A narrower area clips horizontally.
    /// Rebuild on resize to rewrap instead.
    #[must_use]
    pub fn view(&self, scroll: usize) -> DocumentView<'_> {
        DocumentView {
            document: self,
            scroll,
            marks: None,
        }
    }
}

/// Borrowed viewport returned by [`MarkdownDocument::view`].
#[derive(Debug, Clone, Copy)]
pub struct DocumentView<'a> {
    document: &'a MarkdownDocument,
    scroll: usize,
    marks: Option<&'a TextMarks>,
}

impl<'a> DocumentView<'a> {
    /// Paint a document pane that owns its background, reusing rasterized
    /// rows as it scrolls. Unstyled cells replace the previous content.
    /// Preallocate one [`RowCache::with_size`] per visible pane.
    /// The ordinary [`Widget`] render path preserves underlying styles.
    ///
    /// ```
    /// use rstui_core::{Buffer, Rect, RowCache};
    /// use rstui_widgets::Markdown;
    /// let area = Rect::new(0, 0, 80, 24);
    /// let doc = Markdown::new("# Activity").prepare(area.width);
    /// let cache = RowCache::with_size(area.size());
    /// let mut screen = Buffer::empty(area);
    /// doc.view(0).render_opaque(area, &mut screen, &cache);
    /// ```
    pub fn render_opaque(self, area: Rect, buf: &mut Buffer, cache: &RowCache) {
        let mut base = Cell::EMPTY;
        base.apply_style(self.document.style);
        self.document
            .rows
            .render_opaque(cache, self.scroll, area, buf, base);
        if let Some(marks) = self.marks {
            marks.paint(area, self.scroll, 0, buf);
        }
    }

    /// Overlay annotations prepared for the same document width.
    #[must_use]
    pub fn marks(mut self, marks: &'a TextMarks) -> Self {
        self.marks = Some(marks);
        self
    }
}

impl Widget for DocumentView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.set_style(area, self.document.style);
        super::paint_rows(self.document.lines(), self.scroll, area, buf);
        if let Some(marks) = self.marks {
            marks.paint(area, self.scroll, 0, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, MarkdownTheme};

    #[test]
    fn fragments_are_duplicate_safe_stable_across_widths_and_nested() {
        let text = "# Hello **Rust**!\n\nThis is long enough to wrap\n\n## Hello Rust-1\n\n> ### Hello Rust\n\nHello Rust\n===\n\n# Énergie";
        let narrow = Markdown::new(text).prepare(10);
        let wide = Markdown::new(text).prepare(80);
        for doc in [&narrow, &wide] {
            assert_eq!(
                doc.headings()
                    .iter()
                    .map(|h| h.id.as_str())
                    .collect::<Vec<_>>(),
                [
                    "hello-rust",
                    "hello-rust-1",
                    "hello-rust-2",
                    "hello-rust-3",
                    "énergie"
                ]
            );
            let row = doc.anchor("#hello-rust-2").unwrap();
            assert_eq!(doc.heading_at(row).unwrap().level, 3);
            assert_eq!(doc.heading_at(row - 1).unwrap().title, "Hello Rust-1");
            assert!(doc.anchor("missing").is_none());
        }
        assert!(narrow.anchor("énergie") > wide.anchor("énergie"));
        assert_eq!(Markdown::new(text).prepare(0).line_count(), 0);
    }

    #[test]
    fn scrolled_link_uses_the_real_index_even_without_distinct_styles() {
        let theme = MarkdownTheme {
            link: Style::new(),
            link_focused: Style::new(),
            ..MarkdownTheme::default()
        };
        let md = Markdown::new("[skip](first)\n\n[ab cd](second)[e](third)").theme(theme);
        let doc = md.prepare(3);
        let area = Rect::new(9, 10, 3, 2);
        let scroll = doc.link_row(1).unwrap();
        let regions = doc.link_regions(area, scroll).collect::<Vec<_>>();
        assert_eq!(
            regions,
            [
                LinkRegion {
                    index: 1,
                    rect: Rect::new(9, 10, 2, 1)
                },
                LinkRegion {
                    index: 1,
                    rect: Rect::new(9, 11, 2, 1)
                },
                LinkRegion {
                    index: 2,
                    rect: Rect::new(11, 11, 1, 1)
                }
            ]
        );
        let framed = md.scroll_rows(scroll).block(Block::bordered());
        let outer = Rect::new(8, 9, 5, 4);
        assert_eq!(framed.link_regions(outer), regions);
        let hit = framed
            .link_activation_at(Position::new(11, 11), outer)
            .unwrap();
        assert_eq!((hit.index, hit.href.as_str()), (2, "third"));
        assert_eq!(doc.link_at(Position::new(11, 10), area, scroll), None);
        assert_eq!(doc.link_at(area.position(), area, usize::MAX), None);
    }

    #[test]
    fn link_hits_match_the_painted_cells_in_nested_and_clipped_tables() {
        let text = "> - [A](a)\n> - [**B**](b)\n\n|[C](c)|long name|\n|---:|:---:|\n|long word|[D](d)|\n\n[E](e)";
        for width in [1, 4, 8, 10, 13, 25, 40] {
            let doc = Markdown::new(text).prepare(width);
            assert_eq!(doc.links().len(), 5);
            let cache = RowCache::default();
            for scroll in 0..=doc.line_count() {
                let area = Rect::new(5, 4, width, 5);
                let mut buf = Buffer::empty(area);
                doc.view(scroll).render(area, &mut buf);
                let mut original = Buffer::empty(area);
                Markdown::new(text)
                    .scroll_rows(scroll)
                    .render(area, &mut original);
                assert_eq!(buf, original);
                let mut cached = Buffer::filled(area, Cell::new('x'));
                doc.view(scroll).render_opaque(area, &mut cached, &cache);
                assert_eq!(cached, original);
                for x in area.left()..area.right() {
                    for y in area.top()..area.bottom() {
                        let p = Position::new(x, y);
                        let ch = buf.get(p).unwrap().symbol;
                        assert_eq!(
                            doc.link_at(p, area, scroll),
                            "ABCDE".find(ch),
                            "{width} {p:?} {ch:?} scroll={scroll}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn opaque_scrolling_handles_marks_widths_and_different_sources() {
        let cache = RowCache::default();
        let marks = TextMarks::new(vec![crate::TextMark::line(
            2,
            Style::new().fg(rstui_core::Color::Cyan),
        )]);
        let screen = Rect::new(2, 4, 38, 9);
        for text in [
            "# First\n\n> A **test**\n\nTail",
            "# Second\n\n- [ ] Test\n- [x] Fine",
        ] {
            let doc = Markdown::new(text)
                .style(Style::new().bg(rstui_core::Color::Blue))
                .prepare(23);
            for area in [
                Rect::new(1, 3, 23, 6),
                Rect::new(8, 6, 16, 7),
                Rect::new(0, 0, 65, 20),
            ] {
                for top in [0, 1, 2, 0, usize::MAX, 0] {
                    for marked in [true, false] {
                        let view = doc.view(top);
                        let view = if marked { view.marks(&marks) } else { view };
                        let mut expected = Buffer::filled(screen, Cell::new('x'));
                        expected.clear_region(area);
                        view.render(area, &mut expected);
                        let mut actual = Buffer::filled(screen, Cell::new('x'));
                        view.render_opaque(area, &mut actual, &cache);
                        assert_eq!(actual, expected, "{text:?} {area:?} {top}");
                    }
                }
            }
        }
    }

    #[test]
    fn offsets_larger_than_terminal_coordinates_do_not_wrap() {
        let source = format!("{}# End\n\n[here](#end)", "line\n\n".repeat(32_769));
        let doc = Markdown::new(&source).prepare(16);
        let row = doc.anchor("#end").unwrap();
        assert!(row > usize::from(u16::MAX));
        let area = Rect::new(0, 0, 16, 4);
        let mut via_view = Buffer::empty(area);
        let mut direct = Buffer::empty(area);
        doc.view(row).render(area, &mut via_view);
        Markdown::new(&source)
            .scroll_rows(row)
            .render(area, &mut direct);
        assert_eq!(direct, via_view);
        assert_eq!(via_view.cells()[0].symbol, 'E');
        assert_eq!(doc.link_at(Position::new(0, 2), area, row), Some(0));
    }
}
