//! Prepared document navigation. Geometry is captured by the same layout
//! pass that wraps the text, including quote, list and table prefixes.

use super::{Inline, LinkRegion, Markdown};
use crate::Link;
use rstui_core::{Buffer, Line, Position, Rect, Style, Widget};
use std::{collections::HashMap, ops::Range};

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
    rows: Vec<Line<'static>>,
    links: Vec<Link<'static>>,
    navigation: Navigation,
}

#[derive(Debug, Default)]
pub(super) struct Navigation {
    headings: Vec<Heading>,
    ids: HashMap<String, usize>,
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
        let mut links = Vec::new();
        let rows = self.layout(width, &mut links, Some(&mut navigation));
        MarkdownDocument {
            width,
            style: self.style,
            rows,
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
        &self.rows
    }
    /// Height without terminal coordinate truncation.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.rows.len()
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
        self.navigation.ids.get(id).map(|&i| self.headings()[i].row)
    }
    /// Last heading at or above this row, for a sticky outline selection.
    #[must_use]
    pub fn heading_at(&self, row: usize) -> Option<&Heading> {
        let i = self.headings().partition_point(|h| h.row <= row);
        i.checked_sub(1).map(|i| &self.headings()[i])
    }
    /// Link registry in reading order, including clipped labels.
    #[must_use]
    pub fn links(&self) -> &[Link<'static>] {
        &self.links
    }
    /// First visible document row of a link, if any cells survived wrapping.
    #[must_use]
    pub fn link_row(&self, index: usize) -> Option<usize> {
        let runs = &self.navigation.runs;
        let i = runs.partition_point(|r| r.index < index);
        runs.get(i).filter(|r| r.index == index).map(|r| r.row)
    }
    /// Only the runs intersecting this inner viewport. Regions are in
    /// absolute screen coordinates, with the same scroll as [`Self::view`].
    pub fn link_regions(&self, area: Rect, scroll: usize) -> impl Iterator<Item = LinkRegion> + '_ {
        let runs = &self.navigation.runs;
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
    /// Resolve a click in logarithmic time plus the links on the clicked row.
    #[must_use]
    pub fn link_at(&self, point: Position, area: Rect, scroll: usize) -> Option<usize> {
        if !area.contains(point) {
            return None;
        }
        let row = scroll.checked_add(usize::from(point.y - area.y))?;
        let x = point.x - area.x;
        let runs = &self.navigation.runs;
        let start = runs.partition_point(|r| r.row < row);
        runs[start..]
            .iter()
            .take_while(|r| r.row == row)
            .find(|r| x >= r.x && x - r.x < r.width)
            .map(|r| r.index)
    }
    /// Borrow visible rows from `scroll`. A narrower area clips horizontally.
    /// Rebuild on resize to rewrap instead.
    #[must_use]
    pub fn view(&self, scroll: usize) -> DocumentView<'_> {
        DocumentView {
            document: self,
            scroll,
        }
    }
}

/// Borrowed viewport returned by [`MarkdownDocument::view`].
#[derive(Debug, Clone, Copy)]
pub struct DocumentView<'a> {
    document: &'a MarkdownDocument,
    scroll: usize,
}

impl Widget for DocumentView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.set_style(area, self.document.style);
        super::paint_rows(&self.document.rows, self.scroll, area, buf);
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
            for scroll in 0..=doc.line_count() {
                let area = Rect::new(5, 4, width, 5);
                let mut buf = Buffer::empty(area);
                doc.view(scroll).render(area, &mut buf);
                let mut original = Buffer::empty(area);
                Markdown::new(text)
                    .scroll_rows(scroll)
                    .render(area, &mut original);
                assert_eq!(buf, original);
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
