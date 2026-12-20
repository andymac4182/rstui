//! Render one block at a time using the same block and inline grammar
//! as an indexed document. Direct draws do not need owned Lines or a
//! registry of every link. For a hit test, keep only the matching target.
use super::{
    Callout, Markdown, diagram_lang,
    fragments::{Definitions, Text},
    highlight_runs, ink, refs, scan, wrap_segment,
};
use crate::inline_vec::InlineVec;
use rstui_core::{Buffer, Cell, InlineText, Position, Rect, Style};

pub(super) fn supports(md: &Markdown<'_>) -> bool {
    md.source.len() <= super::compact::LIMIT && md.diagram_cache.is_none()
}

pub(super) struct Hit {
    pub(super) index: usize,
    pub(super) href: refs::Destination,
}

pub(super) fn hit(md: &Markdown<'_>, at: Position, inner: Rect) -> Option<Hit> {
    let x = usize::from(at.x - inner.x);
    let y = md.scroll.checked_add(usize::from(at.y - inner.y))?;
    draw(md, inner.width, None, Some((x, y))).hit
}

pub(super) fn layout(
    md: &Markdown<'_>,
    width: u16,
    paint: Option<(Rect, &mut Buffer)>,
) -> Option<usize> {
    if !supports(md) {
        return None;
    }
    Some(draw(md, width, paint, None).rows)
}

#[derive(Default)]
struct ResultRows {
    rows: usize,
    hit: Option<Hit>,
}

#[inline(never)]
fn draw<'a>(
    md: &'a Markdown<'a>,
    width: u16,
    paint: Option<(Rect, &mut Buffer)>,
    target: Option<(usize, usize)>,
) -> ResultRows {
    if width == 0 {
        return ResultRows::default();
    }
    let mut lines = InlineVec::<_, 96>::default();
    let mut defs = Definitions::default();
    refs::collect(
        &md.source,
        |s| lines.push(s),
        |key, dest| defs.push((key, dest)),
    );
    let mut view = View {
        md,
        defs: &defs,
        paint,
        target,
        result: ResultRows::default(),
        margin: InlineVec::default(),
        index: 0,
    };
    view.blocks(&lines, usize::from(width), true);
    view.result
}

#[derive(Default)]
struct Margin {
    label: InlineText<24>,
    style: Style,
    first: Option<usize>,
}

struct View<'a, 'b> {
    md: &'a Markdown<'a>,
    defs: &'a Definitions,
    paint: Option<(Rect, &'b mut Buffer)>,
    target: Option<(usize, usize)>,
    result: ResultRows,
    margin: InlineVec<Margin, 6>,
    index: usize,
}

struct Row<'a> {
    visible: &'a mut [Cell],
    left: usize,
    x: usize,
    pointer: Option<usize>,
    hit: &'a mut Option<Hit>,
}

impl Row<'_> {
    fn ch(&mut self, ch: char, style: Style) {
        if self.x >= self.left {
            if let Some(cell) = self.visible.get_mut(self.x - self.left) {
                cell.symbol = ch;
                cell.apply_style(style);
            }
        }
        self.x += 1;
    }

    fn string(&mut self, s: &str, style: Style) {
        for c in s.chars() {
            self.ch(c, style);
        }
    }

    fn fill(&mut self, c: char, n: usize, style: Style) {
        let lo = self.x.saturating_sub(self.left).min(self.visible.len());
        self.x += n;
        let hi = self.x.saturating_sub(self.left).min(self.visible.len());
        Cell::paint_slice(&mut self.visible[lo..hi], c, style);
    }

    fn text(&mut self, text: &Text, start: usize, end: usize, overlay: Style) {
        if let Some(offset) = self.pointer.and_then(|x| x.checked_sub(self.x)) {
            let i = start + offset;
            if i < end {
                if let Some(link) = text.links.iter().find(|l| l.cells.contains(&i)) {
                    *self.hit = Some(Hit {
                        index: link.index,
                        href: link.href.clone(),
                    });
                }
            }
        }
        for &(ch, style) in &text.cells[start..end] {
            self.ch(ch, style.patch(overlay));
        }
    }
}

impl View<'_, '_> {
    fn next(&mut self) -> Row<'_> {
        let y = self.result.rows;
        self.result.rows += 1;
        let mut row = Row {
            visible: &mut [],
            left: 0,
            x: 0,
            pointer: self.target.and_then(|(x, cy)| (y == cy).then_some(x)),
            hit: &mut self.result.hit,
        };
        if let Some((area, buf)) = self.paint.as_mut() {
            if let Some(offset) = y
                .checked_sub(self.md.scroll)
                .filter(|&i| i < usize::from(area.height))
            {
                row.left = usize::from(buf.area().left().saturating_sub(area.left()));
                row.visible =
                    buf.row_slice_mut(area.y.saturating_add(offset as u16), area.x..area.right());
            }
        }
        for m in &self.margin {
            if m.first.is_some_and(|first| first != y) {
                row.fill(' ', m.label.chars().count(), m.style);
            } else {
                row.string(&m.label, m.style);
            }
        }
        row
    }

    fn done(&self) -> bool {
        if let Some((_, y)) = self.target {
            return self.result.rows > y;
        }
        self.paint.as_ref().is_some_and(|(area, _)| {
            self.result.rows >= self.md.scroll.saturating_add(usize::from(area.height))
        })
    }

    fn blocks(&mut self, lines: &[&str], width: usize, spacing: bool) {
        use scan::Part;
        let theme = &self.md.theme;
        let mut first = true;
        let mut i = 0;
        while i < lines.len() && !self.done() {
            let part = scan::take(lines, &mut i, self.margin.len());
            if matches!(part, Part::Blank) {
                continue;
            }
            if spacing && !first {
                self.next();
            }
            first = false;
            match part {
                Part::Blank => {}
                Part::Rule => self.next().fill('─', width, theme.rule),
                Part::Heading(level, text) => self.paragraph(text, Some(level), width),
                Part::Paragraph(level, parts) => {
                    self.paragraph(&scan::join::<512>(parts, ' ', true), level, width)
                }
                Part::Code {
                    lang,
                    lines,
                    indented,
                } => self.code(lang, lines, indented, width),
                Part::Footnote { label, head, more } => {
                    self.paragraph(&scan::footnote(label, head, more), None, width)
                }
                Part::Quote(chunk) => self.quote(chunk, width, spacing),
                Part::List(marker) => self.list(lines, &mut i, marker, width),
                Part::Table(table) => self.table(table, width),
            }
        }
    }

    #[inline(never)]
    fn paragraph(&mut self, src: &str, level: Option<u8>, width: usize) {
        let text = Text::parse(
            src,
            self.md,
            self.defs,
            self.target.is_some(),
            &mut self.index,
        );
        let theme = &self.md.theme;
        let overlay = level.map_or(Style::new(), |level| {
            theme.heading.fg(theme.heading_color(level))
        });
        let mut start = 0;
        for segment in text.cells.split(|&(ch, _)| ch == '\n') {
            wrap_segment(segment, width.max(1), |a, b| {
                self.next().text(&text, start + a, start + b, overlay);
            });
            start += segment.len() + 1;
        }
    }

    #[inline(never)]
    fn quote(&mut self, lines: &[&str], width: usize, spacing: bool) {
        let (note, quoted) = scan::quote(lines);
        let theme = &self.md.theme;
        let rail = note.map_or(theme.quote, |category| theme.quote.fg(category.color()));
        if let Some(category) = note {
            self.callout(category, rail.patch(theme.strong));
        }
        self.margin.push(Margin {
            label: "│ ".into(),
            style: rail,
            first: None,
        });
        self.blocks(&quoted, width.saturating_sub(2), spacing);
        self.margin.pop();
    }

    fn callout(&mut self, category: Callout, style: Style) {
        let mut row = self.next();
        row.string("│ ", style);
        row.string(category.title(), style);
    }

    #[inline(never)]
    fn list(&mut self, lines: &[&str], i: &mut usize, marker: super::ListMarker, width: usize) {
        let (items, loose) = scan::list(lines, i, marker);
        for (n, item) in items.iter().enumerate() {
            if self.done() {
                break;
            }
            if loose && n > 0 {
                self.next();
            }
            let label = if let Some(task) = item.task {
                InlineText::from(if task.checked { "☑ " } else { "☐ " })
            } else if let Some(start) = marker.ordered {
                InlineText::new(format_args!("{}. ", start.saturating_add(n as u64)))
            } else {
                "• ".into()
            };
            let sub_width = width.saturating_sub(label.chars().count());
            let start = self.result.rows;
            self.margin.push(Margin {
                label,
                style: self.md.theme.marker,
                first: Some(start),
            });
            self.blocks(&item.body(lines), sub_width, loose);
            if self.result.rows == start && item.task.is_some() {
                self.next();
            }
            self.margin.pop();
        }
    }

    #[inline(never)]
    fn code(&mut self, lang: &str, lines: &[&str], indented: bool, width: usize) {
        let theme = &self.md.theme;
        if self.md.diagrams {
            if let Some(kind) = diagram_lang(lang) {
                ink::rows(
                    &scan::join::<1024>(lines, '\n', false),
                    kind,
                    width as u16,
                    |cells| {
                        let mut row = self.next();
                        for cell in cells {
                            row.ch(cell.symbol, cell.style());
                        }
                    },
                );
                return;
            }
        }
        if !lang.is_empty() {
            let mut row = self.next();
            let style = theme.code.patch(theme.code_lang);
            for c in lang.chars().take(width) {
                row.ch(c, style);
            }
            row.fill(' ', width.saturating_sub(lang.chars().count()), style);
        }
        let mut comment = false;
        for &line in lines {
            if self.done() {
                break;
            }
            let mut row = self.next();
            let end = row.x + width;
            let text = if indented {
                scan::indented_line(line)
            } else {
                line
            };
            highlight_runs(text, theme, &mut comment, |s, style| {
                for ch in s.chars().take(end - row.x) {
                    row.ch(ch, style);
                }
            });
            row.fill(' ', end - row.x, theme.code);
        }
    }

    #[inline(never)]
    fn table(&mut self, table: &[&str], width: usize) {
        let align = scan::alignments(table[1]).expect("verified delimiter");
        let count = align.len();
        let overhead = 3 * count + 1;
        let mut widths = InlineVec::<_, 16>::filled(1, count);
        let rows = || std::iter::once(table[0]).chain(table[2..].iter().copied());
        let mut index = self.index;
        let md = self.md;
        let theme = &md.theme;
        for line in rows() {
            scan::cells(line, count, |i, src| {
                let text = Text::parse(src, md, self.defs, false, &mut index);
                widths[i] = widths[i].max(text.cells.len());
            });
        }
        if width <= overhead {
            self.index = index;
            return;
        }
        super::fit_widths(&mut widths, width - overhead);
        self.next().rule(&widths, ['┌', '┬', '┐'], theme.rule);
        let track = self.target.is_some();
        let mut links = self.index;
        for (n, line) in rows().enumerate() {
            if self.done() {
                break;
            }
            let overlay = if n == 0 { theme.strong } else { Style::new() };
            self.table_row(line, &widths, &align, overlay, &mut links, track);
            if n == 0 {
                self.next().rule(&widths, ['├', '┼', '┤'], theme.rule);
            }
        }
        self.index = index;
        self.next().rule(&widths, ['└', '┴', '┘'], theme.rule);
    }

    fn table_row(
        &mut self,
        line: &str,
        widths: &[usize],
        align: &[rstui_core::Alignment],
        overlay: Style,
        links: &mut usize,
        track: bool,
    ) {
        let md = self.md;
        let style = md.theme.rule;
        let defs = self.defs;
        let mut row = self.next();
        scan::cells(line, widths.len(), |i, src| {
            row.string("│ ", style);
            let text = Text::parse(src, md, defs, track, links);
            let used = widths[i].min(text.cells.len());
            let (left, right) = super::padding(widths[i] - used, align[i]);
            row.fill(' ', left, Style::new());
            row.text(&text, 0, used, overlay);
            row.fill(' ', right, Style::new());
            row.ch(' ', style);
        });
        row.ch('│', style);
    }
}

impl Row<'_> {
    fn rule(&mut self, widths: &[usize], chars: [char; 3], style: Style) {
        self.ch(chars[0], style);
        for (i, &w) in widths.iter().enumerate() {
            self.fill('─', w + 2, style);
            self.ch(
                if i + 1 == widths.len() {
                    chars[2]
                } else {
                    chars[1]
                },
                style,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Block, MarkdownTheme};
    use rstui_core::{Color, Modifier, Widget};

    fn compare(source: &str, width: u16) {
        let theme = MarkdownTheme {
            code: Style::new().fg(Color::Yellow).bg(Color::Black),
            strong: Style::new().fg(Color::Magenta).add_modifier(Modifier::BOLD),
            ..Default::default()
        };
        let md = Markdown::new(source)
            .theme(theme)
            .style(Style::new().bg(Color::Blue))
            .diagrams(true)
            .focused_link(1);
        let doc = md.prepare(width);
        assert_eq!(
            layout(&md, width, None),
            Some(doc.line_count()),
            "{source:?} w={width}"
        );
        let area = Rect::new(3, 4, width, 12);
        let clip = Rect::new(4, 5, width, 10);
        let mut seed = Cell::new('~');
        seed.apply_style(Style::new().fg(Color::Green).add_modifier(Modifier::ITALIC));
        for y in [
            0,
            1,
            doc.line_count() / 2,
            doc.line_count().saturating_sub(1),
            usize::MAX,
        ] {
            let active = md.clone().scroll_rows(y);
            let mut actual = Buffer::filled(clip, seed);
            let mut expected = actual.clone();
            active.clone().render(area, &mut actual);
            doc.view(y).render(area, &mut expected);
            assert_eq!(
                actual.cells(),
                expected.cells(),
                "source={source:?} w={width} y={y}"
            );
            for region in doc.link_regions(area, y) {
                for x in [region.rect.left(), region.rect.right() - 1] {
                    let point = Position::new(x, region.rect.y);
                    assert_eq!(
                        active.link_at(point, area),
                        Some(region.index),
                        "{source:?} {point:?}"
                    );
                    assert_eq!(
                        active.link_activation_at(point, area),
                        Some(doc.links()[region.index].activate(region.index))
                    );
                }
            }
        }
    }

    #[test]
    fn long_streamed_marker_runs_match_the_bounded_document_parser() {
        for src in [
            format!("{}end", ">".repeat(2000)),
            format!("{}end", "- ".repeat(900)),
            format!("{}end", "> - ".repeat(500)),
            format!("{}λ{}", "[".repeat(400), "](x)".repeat(400)),
            format!("{}λ{}", "![".repeat(325), "](x)".repeat(325)),
        ] {
            compare(&src, 150);
        }
    }

    #[test]
    fn direct_style_scroll_and_hits_match_the_document_model() {
        for source in [
            "# **Status** [guide](#intro)\n\nOne *[two](url)* [link][key]\n[key]: <https://example.org/>",
            "Title\n==\n\n> [!WARNING]\n> [one](a)\n> > *next* <x@y.test>\n>\n> Keep going",
            "4. [x] checked\n    - [ ] [child](here)\n\n5. loose\n   > note\n\n6. end",
            "- [ ]\n- x\n  > nested\n  > ~~~rs\n  > let x = 1;\n  > ~~~",
            "| [link](#first) | x | [third](url) |\n|--|:-:|--:|\n| escaped\\|pipe | [second](url) | c |",
            "a|b\n-|-\n[one](a)|[two](b)\n\n[after](#end)",
            "HTML &copy; &#x2713; <BR> <b>bold</b> <!-- hide --> [a *link*](<url> \"title\")",
            "[^intro]: Read [this](#next)\n    more\n\nA [^intro] and `code` and ![alt](test.png)",
            "---\ntitle: hello\n---\n## [title](#section)\n\n## 例\n中文 [美](https://example.org)",
            "    /*\n     comment */ let x = 1;\n\n<https://example.com>\n[A [nested](x)](y)",
            "    /* comment\n    */\n\n~~~rust\nfn test() {}\n~~~\n\nDone",
            " - one\n\u{2003}continued\n - [checked](url)",
            &"> x\n".repeat(18),
            &format!("- a\n{}\n\nOne [two](x)", "  ***nested***\n".repeat(30)),
        ] {
            for w in [1, 3, 7, 10, 27, 80] {
                compare(source, w);
            }
        }
    }

    #[test]
    fn link_hit_and_activation_use_the_inner_viewport() {
        let area = Rect::new(21, 9, 16, 6);
        let md = Markdown::new("First\n\n> go [here][ref]\n\n[ref]: #next")
            .block(Block::bordered())
            .scroll(2);
        let first = md.link_regions(area)[0];
        let at = first.rect.position();
        assert_eq!(md.link_at(at, area), Some(0));
        assert_eq!(md.link_activation_at(at, area).unwrap().href, "#next");
        assert_eq!(md.link_at(area.position(), area), None);
        assert_eq!(md.scroll_rows(usize::MAX).link_at(at, area), None);
    }
}
