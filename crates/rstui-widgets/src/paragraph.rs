//! [`Paragraph`] — the multi-line text widget for logs, help text,
//! descriptions, and any scrollable read-only copy.
//!
//! [`Text`] / [`Line`] /
//! [`Span`](rstui_core::Span) render exactly as written and clip at the right
//! edge — that is the whole core text model. `Paragraph` is the widget that
//! adds what real content panes need on top of it: soft word [`Wrap`], a
//! vertical/horizontal scroll offset, per-block alignment, and an optional
//! framing [`Block`] — none of which leaks back into the text primitives.

use std::ops::Range;

use crate::block::Block;
use rstui_core::{Alignment, Buffer, Line, Position, Rect, Style, Text, Widget};

#[derive(Debug, Clone)]
enum Source<'a> {
    Plain(&'a str),
    Owned(Text<'a>),
    Borrowed(&'a Text<'a>),
    Lines(&'a [Line<'a>]),
}

impl Default for Source<'_> {
    fn default() -> Self {
        Self::Lines(&[])
    }
}

impl<'a> Source<'a> {
    fn parts(&self) -> (&[Line<'a>], Style, Option<Alignment>) {
        let text = match self {
            Self::Plain(_) => return (&[], Style::new(), None),
            Self::Lines(lines) => return (lines, Style::new(), None),
            Self::Owned(text) => text,
            Self::Borrowed(text) => *text,
        };
        (&text.lines, text.style, text.alignment)
    }
}

/// How [`Paragraph`] reflows lines too wide for its area.
///
/// `trim` controls leading whitespace on every wrapped row: `true` reflows
/// `"  - a long bullet …"` flush-left on each row, `false` keeps the original
/// indentation so continuations line up under the text rather than the bullet.
/// Trailing whitespace at a wrap point is always dropped so alignment stays
/// exact regardless of `trim`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Wrap {
    /// Strip leading whitespace from every wrapped row.
    pub trim: bool,
}

/// A multi-line text widget with optional word [`Wrap`], scroll, alignment,
/// and a framing [`Block`].
///
/// [`Text`] / [`Line`] /
/// [`Span`](rstui_core::Span) render exactly as written and clip at the right
/// edge — that is the whole text model. `Paragraph` is the widget that adds
/// what real content panes need on top of it: soft word wrapping to the
/// available width, a vertical/horizontal scroll offset, per-block alignment,
/// and an optional surrounding [`Block`]. It is the basis for logs, help text,
/// descriptions, and any scrollable read-only copy.
///
/// Styling cascades paragraph → text → line → span (the same
/// [`Style::patch`](rstui_core::Style) model [`Text`] uses);
/// the paragraph style also fills the content area so a background covers the
/// whole region.
///
/// Without [`wrap`](Self::wrap) each [`Line`] is one row
/// (offset by the horizontal scroll, clipped at the right edge). With it,
/// lines too wide for the area reflow at word boundaries and a single word
/// wider than the area is hard split across rows. A blank source line always
/// occupies a row so vertical spacing is preserved.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Position, Rect, Widget};
/// use rstui_widgets::{Paragraph, Wrap};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 6, 3));
/// Paragraph::new("the quick brown")
///     .wrap(Wrap { trim: true })
///     .render(buf.area(), &mut buf);
///
/// // Soft-wrapped at word boundaries to the 6-cell width.
/// assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 't'); // "the"
/// assert_eq!(buf.get(Position::new(0, 1)).unwrap().symbol, 'q'); // "quick"
/// assert_eq!(buf.get(Position::new(0, 2)).unwrap().symbol, 'b'); // "brown"
/// ```
#[derive(Debug, Default, Clone)]
pub struct Paragraph<'a> {
    text: Source<'a>,
    block: Option<Block<'a>>,
    style: Style,
    wrap: Option<Wrap>,
    scroll: (u16, usize),
    alignment: Option<Alignment>,
}

impl<'a> Paragraph<'a> {
    /// A left-aligned, unwrapped paragraph of `text` with no block.
    pub fn new(text: impl Into<Text<'a>>) -> Self {
        Self {
            text: Source::Owned(text.into()),
            ..Self::default()
        }
    }

    /// Borrow plain text directly, retaining the full paragraph API without
    /// allocating a line or span vector. Newlines follow the same splitting
    /// rule as constructing a paragraph from a string.
    #[must_use]
    pub fn plain(text: &'a str) -> Self {
        Self {
            text: Source::Plain(text),
            ..Self::default()
        }
    }

    /// Borrows existing styled text so repeated draws reuse its lines and spans.
    /// Scrolling, alignment and wrapping work as in [`Self::new`].
    #[must_use]
    pub fn from_text(text: &'a Text<'a>) -> Self {
        Self {
            text: Source::Borrowed(text),
            ..Self::default()
        }
    }

    /// Borrows already styled lines, including a single line via
    /// `std::slice::from_ref`. No intermediate text or span vectors.
    #[must_use]
    pub fn from_lines(lines: &'a [Line<'a>]) -> Self {
        Self {
            text: Source::Lines(lines),
            ..Self::default()
        }
    }

    /// Frames the paragraph in `block`; content renders into
    /// [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`], beneath the text→line→span cascade. It also
    /// fills the content area so a background covers the whole region.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Enables soft word wrapping with the given [`Wrap`] options.
    #[must_use]
    pub fn wrap(mut self, wrap: Wrap) -> Self {
        self.wrap = Some(wrap);
        self
    }

    /// Sets the scroll offset into the composed text: `x` columns from the
    /// left (only meaningful without [`wrap`](Self::wrap)) and `y` rows from
    /// the top. Accepts a [`Position`] or an `(x, y)` tuple.
    #[must_use]
    pub fn scroll(mut self, offset: impl Into<Position>) -> Self {
        let offset = offset.into();
        self.scroll = (offset.x, usize::from(offset.y));
        self
    }

    /// Skip logical rows, including offsets beyond the terminal coordinate range.
    /// Keeps any horizontal offset set by [`scroll`](Self::scroll).
    #[must_use]
    pub fn scroll_rows(mut self, rows: usize) -> Self {
        self.scroll.1 = rows;
        self
    }

    /// Sets the default alignment for lines that do not set their own.
    #[must_use]
    pub fn alignment(mut self, alignment: Alignment) -> Self {
        self.alignment = Some(alignment);
        self
    }

    /// Left-aligns lines without their own alignment.
    #[must_use]
    pub fn left_aligned(self) -> Self {
        self.alignment(Alignment::Left)
    }

    /// Centers lines without their own alignment.
    #[must_use]
    pub fn centered(self) -> Self {
        self.alignment(Alignment::Center)
    }

    /// Right-aligns lines without their own alignment.
    #[must_use]
    pub fn right_aligned(self) -> Self {
        self.alignment(Alignment::Right)
    }

    /// The number of rows this paragraph composes into at content `width`.
    ///
    /// Uses the same row boundaries as rendering, without storing rows.
    /// A framing [`block`](Self::block)'s rows are the caller's to add.
    #[must_use]
    pub fn line_count(&self, width: u16) -> usize {
        if let Source::Plain(text) = self.text {
            let Some(wrap) = self.wrap else {
                return text.split('\n').count();
            };
            let mut count = 0;
            for line in text.split('\n') {
                wrap_chars(line.chars(), width.into(), wrap.trim, |_| {
                    count += 1;
                    true
                });
            }
            return count;
        }
        let Some(wrap) = self.wrap else {
            return self.text.parts().0.len();
        };
        let mut count = 0;
        for line in self.text.parts().0 {
            wrapped_rows(line, usize::from(width), wrap.trim, |_| {
                count += 1;
                true
            });
        }
        count
    }
}

/// Emits visible character ranges in source order. Spans are transparent to
/// word boundaries. The renderer can stop as soon as the viewport is full.
/// `start..pos` includes pending whitespace, `start..end` excludes it.
fn wrapped_rows(line: &Line<'_>, width: usize, trim: bool, emit: impl FnMut(Range<usize>) -> bool) {
    wrap_chars(
        line.spans.iter().flat_map(|s| s.content.chars()),
        width,
        trim,
        emit,
    );
}

fn wrap_chars(
    chars: impl Iterator<Item = char>,
    width: usize,
    trim: bool,
    mut emit: impl FnMut(Range<usize>) -> bool,
) {
    if width == 0 {
        emit(0..0);
        return;
    }
    let mut chars = chars.peekable();
    let (mut start, mut end, mut pos) = (0, 0, 0);
    while let Some(ch) = chars.next() {
        let whitespace = ch.is_whitespace();
        let token = pos;
        pos += 1;
        while chars.next_if(|c| c.is_whitespace() == whitespace).is_some() {
            pos += 1;
        }

        if whitespace {
            // An overflowing run is dropped as a whole. Even when the run
            // ends the source line, the final empty row below still counts.
            if trim && start == token {
                start = pos;
                end = pos;
            } else if pos - start > width {
                if !emit(start..end) {
                    return;
                }
                start = pos;
                end = pos;
            }
            continue;
        }

        // Keep a word intact when it fits a fresh row. A longer word fills
        // any remaining columns first, then splits at the right edge.
        if pos - start > width && (pos - token <= width || token - start == width) {
            if !emit(start..end) {
                return;
            }
            start = token;
        }
        while pos - start > width {
            if !emit(start..start + width) {
                return;
            }
            start += width;
        }
        end = pos;
    }
    emit(start..end);
}

impl Paragraph<'_> {
    /// Paints plain, left-aligned wrapped text without preparing a Text tree.
    /// The same row breaks apply as with a wrapped paragraph.
    pub fn render_wrapped(text: &str, wrap: Wrap, style: Style, area: Rect, buf: &mut Buffer) {
        Paragraph::plain(text)
            .style(style)
            .wrap(wrap)
            .render(area, buf);
    }
}

impl Widget for Paragraph<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let area = Rect::new(area.x, area.y, area.width, area.height);
        let Paragraph {
            text,
            block,
            style,
            wrap,
            scroll,
            alignment,
        } = self;

        // The block (if any) frames the content and reserves the inner area.
        let inner = match &block {
            Some(b) => b.inner(area),
            None => area,
        };
        if let Some(b) = block {
            b.render(area, buf);
        }
        if inner.is_empty() {
            return;
        }

        // Paragraph base fills the content area so a background covers the
        // whole region; glyphs then layer the text→line→span cascade on top.
        buf.set_style(inner, style);

        let mut rows = Rows {
            area: inner,
            scroll,
            wrap,
            buf,
        };
        if let Source::Plain(plain) = text {
            let align = alignment.unwrap_or_default();
            let skip = if wrap.is_none() {
                std::mem::take(&mut rows.scroll.1)
            } else {
                0
            };
            for line in plain.split('\n').skip(skip) {
                rows.plain_line(line, style, align);
                if rows.area.is_empty() {
                    break;
                }
            }
            return;
        }
        let (lines, text_style, text_alignment) = text.parts();
        let base = style.patch(text_style);
        // A source line is one output row without wrapping. Slice the
        // borrowed index once, even when the scroll is millions of rows.
        let lines = if wrap.is_none() {
            &lines[std::mem::take(&mut rows.scroll.1).min(lines.len())..]
        } else {
            lines
        };
        for line in lines {
            let align = line
                .alignment
                .or(text_alignment)
                .or(alignment)
                .unwrap_or_default();
            let line_style = base.patch(line.style);
            rows.line(
                line.spans
                    .iter()
                    .map(|span| (span.content.as_ref(), line_style.patch(span.style))),
                align,
            );
            if rows.area.height == 0 {
                break;
            }
        }
    }
}

impl Paragraph<'_> {
    /// Paint plain multiline text directly from a borrowed string. Stops at
    /// the bottom edge without collecting lines or spans. Returns rows used.
    pub fn render_plain(
        text: &str,
        style: Style,
        wrap: Option<Wrap>,
        area: Rect,
        buf: &mut Buffer,
    ) -> u16 {
        let area = Rect::new(area.x, area.y, area.width, area.height);
        if area.is_empty() {
            return 0;
        }
        let mut rows = Rows {
            area,
            scroll: (0, 0),
            wrap,
            buf,
        };
        for line in text.split('\n') {
            if rows.area.is_empty() {
                break;
            }
            rows.plain_line(
                line.strip_suffix('\r').unwrap_or(line),
                style,
                Alignment::Left,
            );
        }
        area.height - rows.area.height
    }

    /// Paint styled runs containing embedded newlines. Styles survive
    /// line breaks and adjacent runs still form one word. Returns the
    /// number of visual rows consumed, including empty lines.
    pub fn render_multiline_runs<'a>(
        runs: impl Iterator<Item = (&'a str, Style)> + Clone,
        align: Alignment,
        wrap: Option<Wrap>,
        area: Rect,
        buf: &mut Buffer,
    ) -> u16 {
        let area = Rect::new(area.x, area.y, area.width, area.height);
        if area.is_empty() {
            return 0;
        }
        let mut rows = Rows {
            area,
            scroll: (0, 0),
            wrap,
            buf,
        };
        let mut input = LogicalRuns::new(runs);
        loop {
            rows.line(input.clone(), align);
            if rows.area.height == 0 || !input.advance() {
                break;
            }
        }
        area.height - rows.area.height
    }

    /// Height of [`Self::render_multiline_runs`] at a particular width.
    /// With a width of zero each logical line counts as one row, like
    /// [`Self::line_count`].
    pub fn count_multiline_runs<'a>(
        runs: impl Iterator<Item = (&'a str, Style)>,
        wrap: Option<Wrap>,
        width: u16,
    ) -> usize {
        if wrap.is_none() || width == 0 {
            return 1 + runs
                .map(|(text, _)| text.bytes().filter(|&b| b == b'\n').count())
                .sum::<usize>();
        }
        let mut input = LogicalRuns::new(runs);
        let mut count = 0;
        loop {
            wrap_chars(
                input.by_ref().flat_map(|(s, _)| s.chars()),
                width.into(),
                wrap.is_some_and(|w| w.trim),
                |_| {
                    count += 1;
                    true
                },
            );
            if !input.advance() {
                return count;
            }
        }
    }

    /// Paints one line of borrowed styled runs, with optional wrapping.
    /// Runs may come from a model iterator. Words can cross run boundaries.
    pub fn render_runs<'a>(
        runs: impl Iterator<Item = (&'a str, Style)> + Clone,
        align: Alignment,
        wrap: Option<Wrap>,
        area: Rect,
        buf: &mut Buffer,
    ) {
        let area = Rect::new(area.x, area.y, area.width, area.height);
        if !area.is_empty() {
            Rows {
                area,
                scroll: (0, 0),
                wrap,
                buf,
            }
            .line(runs, align);
        }
    }
}

// Lend the existing single-line layouter one logical line at a time.
// After a split, retain even an empty tail. A trailing newline has a
// final blank line, and a later span may continue that same line.
#[derive(Clone)]
struct LogicalRuns<'a, I> {
    runs: I,
    tail: Option<(&'a str, Style)>,
    split: bool,
}

impl<'a, I: Iterator<Item = (&'a str, Style)>> LogicalRuns<'a, I> {
    fn new(runs: I) -> Self {
        Self {
            runs,
            tail: None,
            split: false,
        }
    }
    fn advance(&mut self) -> bool {
        // A clipped row may leave unvisited spans on this line.
        self.by_ref().for_each(drop);
        std::mem::take(&mut self.split)
    }
}

impl<'a, I: Iterator<Item = (&'a str, Style)>> Iterator for LogicalRuns<'a, I> {
    type Item = (&'a str, Style);
    fn next(&mut self) -> Option<Self::Item> {
        if self.split {
            return None;
        }
        let (text, style) = self.tail.take().or_else(|| self.runs.next())?;
        match text.split_once('\n') {
            None => Some((text, style)),
            Some((line, rest)) => {
                self.tail = Some((rest, style));
                self.split = true;
                Some((line, style))
            }
        }
    }
}

struct Rows<'a> {
    area: Rect,
    scroll: (u16, usize),
    wrap: Option<Wrap>,
    buf: &'a mut Buffer,
}

fn aligned_start(area: Rect, align: Alignment, drawn: u16) -> u16 {
    match align {
        Alignment::Left => area.x,
        Alignment::Right => area.right() - drawn,
        Alignment::Center => area.x + (area.width - drawn) / 2,
    }
}

impl Rows<'_> {
    // A plain ASCII line has byte indices equal to source columns, so the
    // row ranges yielded by the wrapper can be written directly.
    fn plain_line(&mut self, text: &str, style: Style, align: Alignment) {
        let Some(wrap) = self.wrap.filter(|_| text.is_ascii()) else {
            self.line(std::iter::once((text, style)), align);
            return;
        };
        let width = usize::from(self.area.width);
        wrap_chars(text.bytes().map(char::from), width, wrap.trim, |range| {
            if self.scroll.1 > 0 {
                self.scroll.1 -= 1;
                return true;
            }
            let drawn = range.len().min(width) as u16;
            let start = aligned_start(self.area, align, drawn);
            self.buf.set_str(
                Position::new(start, self.area.y),
                &text[range.start..range.start + usize::from(drawn)],
                style,
            );
            self.area.y += 1;
            self.area.height -= 1;
            self.area.height > 0
        });
    }

    fn unwrapped<'a>(
        &mut self,
        runs: impl Iterator<Item = (&'a str, Style)> + Clone,
        align: Alignment,
    ) {
        if self.scroll.1 > 0 {
            self.scroll.1 -= 1;
            return;
        }
        let skip = usize::from(self.scroll.0);
        let area = self.area;
        let x = if align == Alignment::Left {
            area.x
        } else {
            let limit = skip + usize::from(area.width);
            let mut len = 0;
            for (text, _) in runs.clone() {
                if text.len() >= limit - len {
                    // Only count to the point where alignment no longer
                    // changes the origin, even on a multi-megabyte line.
                    let remaining = limit - len;
                    if text.as_bytes()[..remaining].is_ascii() {
                        len = limit;
                        break;
                    }
                    len += text.chars().take(remaining).count();
                    if len == limit {
                        break;
                    }
                } else {
                    len += text.chars().count();
                }
            }
            aligned_start(area, align, len.saturating_sub(skip) as u16)
        };
        self.buf
            .set_runs(Position::new(x, area.y), area.right() - x, skip, runs);
        self.area.y += 1;
        self.area.height -= 1;
    }

    fn line<'a>(&mut self, runs: impl Iterator<Item = (&'a str, Style)> + Clone, align: Alignment) {
        let Some(w) = self.wrap else {
            self.unwrapped(runs, align);
            return;
        };
        let inner = &mut self.area;
        let width = usize::from(inner.width);
        let mut glyphs = runs
            .clone()
            .flat_map(|(text, style)| text.chars().map(move |ch| (ch, style)));
        // Advance through the styled glyphs once, including skipped
        // whitespace and horizontally clipped columns between rows.
        let mut consumed = 0;
        let paint = |range: Range<usize>| {
            if self.scroll.1 > 0 {
                self.scroll.1 -= 1;
                return true;
            }
            let drawn = range.len().min(width) as u16;
            let x = aligned_start(*inner, align, drawn);
            let clipped = self.buf.area().left().saturating_sub(x);
            let cells = self.buf.row_slice_mut(inner.y, x..x + drawn);
            if !cells.is_empty() {
                let first = range.start + usize::from(clipped);
                let visible = glyphs.by_ref().skip(first - consumed);
                for (cell, (ch, style)) in cells.iter_mut().zip(visible) {
                    cell.symbol = ch;
                    cell.apply_style(style);
                }
                consumed = first + cells.len();
            }
            inner.y += 1;
            inner.height -= 1;
            inner.height > 0
        };
        wrap_chars(
            runs.flat_map(|(text, _)| text.chars()),
            width,
            w.trim,
            paint,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Color, Modifier, Span};

    /// Renders `widget` into a fresh `width`×`height` buffer and returns the
    /// glyphs as one newline-terminated line per row.
    fn lines<W: Widget>(widget: W, width: u16, height: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push(buf.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn multiline_run_breaks_match_a_prebuilt_paragraph() {
        let normal = Style::new().fg(Color::Cyan);
        let emphasis = Style::new().bg(Color::Blue).add_modifier(Modifier::BOLD);
        for parts in [
            [
                ("abc\nd", normal),
                ("ef   ghi\n\n", emphasis),
                ("j\n", normal),
            ],
            [("\n\n", normal), ("", emphasis), ("", normal)],
            [("界🦀", normal), ("Δξη", emphasis), ("  a  b", normal)],
            [("ab ", normal), ("cd\ndef", emphasis), ("ghi   ", normal)],
        ] {
            let mut expected = vec![Line::default()];
            for (text, style) in parts {
                for (i, s) in text.split('\n').enumerate() {
                    if i > 0 {
                        expected.push(Line::default());
                    }
                    expected
                        .last_mut()
                        .unwrap()
                        .push_span(Span::styled(s, style));
                }
            }
            for align in [Alignment::Left, Alignment::Right, Alignment::Center] {
                for wrap in [None, Some(Wrap { trim: true }), Some(Wrap { trim: false })] {
                    for width in 1..=17 {
                        let mut para = Paragraph::from_lines(&expected).alignment(align);
                        if let Some(w) = wrap {
                            para = para.wrap(w);
                        }
                        let count = Paragraph::count_multiline_runs(parts.into_iter(), wrap, width);
                        assert_eq!(count, para.line_count(width));
                        for height in [1, 3, 24] {
                            let area = Rect::new(2, 1, width, height);
                            let mut a = Buffer::empty(area);
                            let mut b = a.clone();
                            para.clone().render(area, &mut a);
                            let n = Paragraph::render_multiline_runs(
                                parts.into_iter(),
                                align,
                                wrap,
                                area,
                                &mut b,
                            );
                            assert_eq!(usize::from(n), count.min(usize::from(height)));
                            assert_eq!(a, b);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scrolled_aligned_runs_match_individual_character_positions() {
        let spans = [
            Span::styled("aΔ", Style::new().fg(Color::Cyan)),
            Span::raw("  test  "),
            Span::styled(
                "🙂end",
                Style::new().bg(Color::Red).add_modifier(Modifier::BOLD),
            ),
        ];
        let lines = [
            Line::raw("do not draw"),
            Line::from(spans.to_vec()),
            Line::raw(""),
        ];
        let area = Rect::new(2, 1, 20, 2);
        for x in [0, 2, 5, 10] {
            for width in [1, 3, 9, 19, 22] {
                for shift in [0, 1, 2, 7, 11, 12, 16, 30, u16::MAX] {
                    for align in [Alignment::Left, Alignment::Right, Alignment::Center] {
                        let mut actual = Buffer::empty(Rect::new(x, 1, width, 2));
                        let mut expected = actual.clone();
                        Paragraph::from_lines(&lines)
                            .alignment(align)
                            .scroll((shift, 1))
                            .render(area, &mut actual);
                        let text = spans
                            .iter()
                            .flat_map(|s| s.content.chars().map(|ch| (ch, s.style)))
                            .skip(usize::from(shift))
                            .take(20)
                            .collect::<Vec<_>>();
                        let pad = 20 - text.len() as u16;
                        let start = 2 + match align {
                            Alignment::Left => 0,
                            Alignment::Right => pad,
                            Alignment::Center => pad / 2,
                        };
                        for (i, (ch, style)) in text.into_iter().enumerate() {
                            expected.set_cell(Position::new(start + i as u16, 1), ch, style);
                        }
                        assert_eq!(actual, expected);
                    }
                }
            }
        }
        let mut buf = Buffer::empty(area);
        Paragraph::from_lines(&lines)
            .scroll_rows(usize::MAX)
            .render(area, &mut buf);
        assert_eq!(buf, Buffer::empty(area));
    }

    #[test]
    fn plain_wrapped_clips_like_styled_spans_with_ascii_whitespace_and_unicode() {
        for s in [
            "ab\t c  d   \n    j",
            "ab\u{b}cd \u{c} ghi\nend\n",
            "   \nABC    DEF\n",
            "123456789  x\n🙂 🙂",
        ] {
            for width in 1..=14 {
                for trim in [true, false] {
                    let area = Rect::new(0, 0, width, 6);
                    let style = Style::new().fg(Color::Yellow).bg(Color::Green);
                    let mut a = Buffer::empty(Rect::new(2, 1, 9, 4));
                    let mut b = a.clone();
                    Paragraph::render_wrapped(s, Wrap { trim }, style, area, &mut a);
                    Paragraph::new(s)
                        .style(style)
                        .wrap(Wrap { trim })
                        .render(area, &mut b);
                    assert_eq!(a, b);
                }
            }
        }
    }

    #[test]
    fn borrowed_plain_matches_owned_scroll_wrap_and_alignment() {
        for text in [
            "",
            "a\n\nb\n",
            "a b  é 12345🙂\r\n   long token",
            "a    b\n\n ",
        ] {
            for width in 0..10 {
                for align in [Alignment::Left, Alignment::Center, Alignment::Right] {
                    for wrap in [None, Some(Wrap { trim: true }), Some(Wrap { trim: false })] {
                        let style = Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD);
                        let configure = |mut p: Paragraph<'static>| {
                            if let Some(w) = wrap {
                                p = p.wrap(w);
                            }
                            p.scroll((1, 1)).alignment(align).style(style)
                        };
                        let borrowed = configure(Paragraph::plain(text));
                        let rich = configure(Paragraph::new(text));
                        assert_eq!(borrowed.line_count(width), rich.line_count(width));
                        let area = Rect::new(2, 3, width, 8);
                        let mut actual = Buffer::empty(Rect::new(3, 2, 7, 7));
                        let mut expected = actual.clone();
                        borrowed.render(area, &mut actual);
                        rich.render(area, &mut expected);
                        assert_eq!(actual, expected);
                    }
                }
            }
        }
    }

    #[test]
    fn borrowed_runs_clip_at_coordinate_limits() {
        let edge = u16::MAX - 1;
        let area = Rect {
            x: edge,
            y: edge,
            width: 5,
            height: 9,
        };
        let mut buf = Buffer::empty(Rect::new(edge, edge, 1, 1));
        let wrap = Wrap { trim: true };
        assert_eq!(
            Paragraph::render_plain("a long word\nb", Style::new(), Some(wrap), area, &mut buf),
            1
        );
        assert_eq!(buf.get(area.position()).unwrap().symbol, 'a');
        Paragraph::render_runs(
            std::iter::once(("bj", Style::new())),
            Alignment::Right,
            Some(wrap),
            area,
            &mut buf,
        );
        assert_eq!(buf.get(area.position()).unwrap().symbol, 'b');
        Paragraph::render_wrapped("cake", wrap, Style::new(), area, &mut buf);
        assert_eq!(buf.get(area.position()).unwrap().symbol, 'c');
        assert_eq!(
            Paragraph::render_plain(
                "xy",
                Style::new(),
                None,
                Rect::new(u16::MAX, edge, 1, 1),
                &mut buf
            ),
            0
        );
    }

    #[test]
    fn paragraph_without_wrap_is_one_clipped_row_per_source_line() {
        // No wrap: each `\n`-split line is exactly one row, clipped at the
        // right edge — the same rule the bare text model already follows.
        assert_eq!(
            lines(Paragraph::new("abcdef\nXY"), 4, 3),
            "abcd\nXY  \n    \n"
        );
    }

    #[test]
    fn wrap_breaks_at_word_boundaries() {
        assert_eq!(
            lines(
                Paragraph::new("the quick brown").wrap(Wrap { trim: true }),
                6,
                3
            ),
            "the   \nquick \nbrown \n"
        );
    }

    #[test]
    fn wrap_trim_controls_leading_whitespace_only() {
        // trim:false keeps the original indentation on the first row…
        assert_eq!(
            lines(Paragraph::new("  ab cd").wrap(Wrap { trim: false }), 4, 2),
            "  ab\ncd  \n"
        );
        // …trim:true strips it. Both wrap "cd" identically (no leading space
        // on a continuation row either way).
        assert_eq!(
            lines(Paragraph::new("  ab cd").wrap(Wrap { trim: true }), 4, 2),
            "ab  \ncd  \n"
        );
    }

    #[test]
    fn wrap_hard_splits_a_word_wider_than_the_area() {
        assert_eq!(
            lines(Paragraph::new("abcdefg").wrap(Wrap { trim: false }), 3, 3),
            "abc\ndef\ng  \n"
        );
    }

    #[test]
    fn the_space_at_a_wrap_point_is_dropped() {
        // "aaa bbb" at width 3 yields two full rows, not "aaa " (width 4) or a
        // leading-space "bbb" — trailing-whitespace trim keeps widths exact.
        assert_eq!(
            lines(Paragraph::new("aaa bbb").wrap(Wrap { trim: false }), 3, 2),
            "aaa\nbbb\n"
        );
    }

    #[test]
    fn a_blank_source_line_still_occupies_a_row() {
        assert_eq!(lines(Paragraph::new("a\n\nb"), 3, 3), "a  \n   \nb  \n");
    }

    #[test]
    fn vertical_scroll_skips_composed_rows() {
        let p = Paragraph::new("l0\nl1\nl2\nl3").scroll((0, 2));
        assert_eq!(lines(p, 2, 2), "l2\nl3\n");
    }

    #[test]
    fn horizontal_scroll_skips_columns_without_wrap() {
        // x scroll drops leading columns of each row (no-wrap only).
        assert_eq!(
            lines(Paragraph::new("abcdef").scroll((2, 0)), 3, 1),
            "cde\n"
        );
    }

    #[test]
    fn block_frames_content_in_the_inner_area() {
        assert_eq!(
            lines(Paragraph::new("hi").block(Block::bordered()), 4, 3),
            "┌──┐\n│hi│\n└──┘\n"
        );
    }

    #[test]
    fn a_block_too_small_for_an_inner_area_draws_no_content() {
        // inner() collapses to empty; the block still renders, content does
        // not (and nothing panics).
        assert_eq!(
            lines(Paragraph::new("Z").block(Block::bordered()), 2, 2),
            "┌┐\n└┘\n"
        );
    }

    #[test]
    fn borrowed_spans_keep_style_across_scroll_wrap_and_both_clip_edges() {
        let text = Text::from(Line::from(vec![
            Span::raw("ab "),
            Span::styled("cδe", Style::new().fg(Color::Red)),
            Span::styled("fg  hi", Style::new().fg(Color::Green)),
        ]));
        // The five-character word fills the previous row's last column,
        // then wraps across a span boundary. Only columns 1 and 2 are on
        // the buffer, and the first composed row is scrolled away.
        let mut buf = Buffer::empty(Rect::new(1, 0, 2, 2));
        Paragraph::from_text(&text)
            .wrap(Wrap { trim: false })
            .scroll((3, 1))
            .render(Rect::new(0, 0, 4, 2), &mut buf);
        let row: Vec<_> = buf.cells().iter().map(|c| (c.symbol, c.fg)).collect();
        assert_eq!(
            row,
            [
                ('e', Color::Red),
                ('f', Color::Green),
                ('i', Color::Green),
                (' ', Color::Reset),
            ]
        );
    }

    #[test]
    fn alignment_positions_each_row() {
        assert_eq!(lines(Paragraph::new("hi").right_aligned(), 5, 1), "   hi\n");
        assert_eq!(lines(Paragraph::new("hi").centered(), 5, 1), " hi  \n");
    }

    #[test]
    fn style_cascades_paragraph_text_line_span_and_fills_the_area() {
        let p = Paragraph::new(
            Text::from(vec![
                Line::from(vec![
                    Span::styled("X", Style::new().fg(Color::Red)),
                    Span::raw("y"),
                ])
                .style(Style::new().add_modifier(Modifier::BOLD)),
            ])
            .style(Style::new().fg(Color::Green)),
        )
        .style(Style::new().bg(Color::Blue));
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        p.render(buf.area(), &mut buf);

        // Span fg wins; line BOLD + paragraph bg cascade through.
        let x = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(x.symbol, 'X');
        assert_eq!(x.fg, Color::Red);
        assert_eq!(x.bg, Color::Blue);
        assert!(x.modifier.contains(Modifier::BOLD));

        // The raw span inherits the text-level green (no span fg of its own).
        let y = buf.get(Position::new(1, 0)).unwrap();
        assert_eq!(y.symbol, 'y');
        assert_eq!(y.fg, Color::Green);
        assert!(y.modifier.contains(Modifier::BOLD));

        // The paragraph style also fills the empty cell past the text.
        let pad = buf.get(Position::new(2, 0)).unwrap();
        assert_eq!(pad.symbol, ' ');
        assert_eq!(pad.bg, Color::Blue);
        assert_eq!(pad.fg, Color::Reset);
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        Paragraph::new("hello")
            .wrap(Wrap { trim: true })
            .render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }

    // The original length-based wrap calculation remains an independent
    // oracle for whitespace runs, hard splits and zero-width rows.
    fn count_rows(text: &Text, wrap: Option<Wrap>, width: usize) -> usize {
        let mut count = 0usize;
        for line in &text.lines {
            match wrap {
                Some(w) => {
                    let chars: Vec<char> = line
                        .spans
                        .iter()
                        .flat_map(|span| span.content.chars())
                        .collect();
                    wrap_count(&chars, width, w.trim, &mut count);
                }
                None => count += 1,
            }
        }
        count
    }

    fn wrap_count(chars: &[char], width: usize, trim: bool, count: &mut usize) {
        if width == 0 {
            *count += 1;
            return;
        }
        let mut cur_len = 0usize;
        let n = chars.len();
        let mut i = 0;
        while i < n {
            let ws = chars[i].is_whitespace();
            let mut j = i;
            while j < n && chars[j].is_whitespace() == ws {
                j += 1;
            }
            let token_len = j - i;
            i = j;
            if ws {
                if trim && cur_len == 0 {
                    // Drop leading whitespace at the start of a row.
                } else if cur_len + token_len <= width {
                    cur_len += token_len;
                } else {
                    // Whitespace would overflow: end the row, drop the spaces.
                    *count += 1;
                    cur_len = 0;
                }
            } else if token_len <= width {
                if cur_len + token_len > width {
                    *count += 1;
                    cur_len = 0;
                }
                cur_len += token_len;
            } else {
                // A single word wider than the whole row: hard split it.
                let mut k = 0;
                while k < token_len {
                    if cur_len == width {
                        *count += 1;
                        cur_len = 0;
                    }
                    let take = (width - cur_len).min(token_len - k);
                    cur_len += take;
                    k += take;
                }
            }
        }
        // Final `flush_row`.
        *count += 1;
    }

    #[test]
    fn line_count_exactly_matches_original_wrapping() {
        let texts: Vec<Text> = vec![
            Text::from(""),
            Text::from("a"),
            Text::from("hello world"),
            Text::from("the quick brown fox"),
            Text::from("  leading and trailing   "),
            Text::from("a\nbb\nccc"),
            Text::from("\n\n\n"),
            Text::from("supercalifragilistic"),
            Text::from("a verylongunbreakableword b"),
            Text::from("line one\n\n  indented two  \nthree"),
            Text::from("café résumé naïve"),
            Text::from("tab\tseparated\twords"),
            Text::from("trailing spaces   \nnext"),
            // Multi-span styled line: the same glyphs split across spans with
            // different styles must count identically (styles never wrap).
            Text::from(Line::from(vec![
                Span::styled("the qui", Style::default().fg(Color::Red)),
                Span::raw("ck br"),
                Span::styled("own", Style::default().add_modifier(Modifier::BOLD)),
            ])),
        ];
        let wraps = [None, Some(Wrap { trim: false }), Some(Wrap { trim: true })];
        for text in &texts {
            for &wrap in &wraps {
                for width in [0u16, 1, 2, 3, 4, 5, 7, 11, 20, 80] {
                    let p = {
                        let mut p = Paragraph::new(text.clone());
                        if let Some(w) = wrap {
                            p = p.wrap(w);
                        }
                        p
                    };
                    let authoritative = count_rows(text, wrap, usize::from(width));
                    assert_eq!(
                        p.line_count(width),
                        authoritative,
                        "row count changed: text={text:?} \
                         wrap={wrap:?} width={width}"
                    );
                }
            }
        }
    }
}
