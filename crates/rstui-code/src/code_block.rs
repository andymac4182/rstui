//! Prepared, read-only code with theme-independent tokens and source mapping.
//!
//! ```
//! use rstui_code::{CodeBlock, CodeDocument, Language, SemanticSpan, SyntaxKind, SyntaxStyles};
//! use rstui_core::{Buffer, Color, Rect, Style, Widget};
//! let mut code = CodeDocument::new("fn main() {}\n").lexical(Language::Rust);
//! code.apply([SemanticSpan::new(3..7, SyntaxKind::Function)]);
//! let mut buffer = Buffer::empty(Rect::new(0, 0, 80, 5));
//! let palette = SyntaxStyles { function: Style::new().fg(Color::Cyan), ..Default::default() };
//! CodeBlock::new(&code).file("main.rs").syntax(&palette).render(buffer.area(), &mut buffer);
//! ```

use crate::{Analyzer, Language, LexState, LineNumberGutter, SyntaxKind, SyntaxStyles, TsLanguage};
use rstui_core::{Buffer, Modifier, Position, Rect, Style, Widget};
use rstui_widgets::TextMarks;
use std::{borrow::Cow, ops::Range};

/// A half-open span of source character positions, counting newlines.
/// Nested language and language-server highlights can overlay lexical
/// tokens. Later spans take precedence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticSpan {
    /// Absolute character offsets in [`CodeDocument::source`].
    pub range: Range<usize>,
    /// A theme-independent token category.
    pub kind: SyntaxKind,
}
impl SemanticSpan {
    /// Define a token span.
    #[must_use]
    pub fn new(range: Range<usize>, kind: SyntaxKind) -> Self {
        Self { range, kind }
    }
}

#[derive(Debug, Clone, Copy)]
struct SourceLine {
    byte: usize,
    first: usize,
    width: usize,
}

/// Index source once on load. Character lookup and row access are constant
/// time even when a line extends well beyond the visible viewport. ASCII
/// references the original string. Unicode adds an index of scalar values.
#[derive(Debug)]
pub struct CodeDocument<'a> {
    source: Cow<'a, str>,
    rows: Vec<SourceLine>,
    unicode: Vec<char>,
    kinds: Vec<SyntaxKind>,
    scratch: Vec<char>,
    language: Language,
}

impl<'a> CodeDocument<'a> {
    /// Index the lines of an owned or borrowed string. A terminal newline
    /// belongs to the last line. CRLF occupies two source positions.
    #[must_use]
    pub fn new(source: impl Into<Cow<'a, str>>) -> Self {
        let source = source.into();
        let unicode = if source.is_ascii() {
            Vec::new()
        } else {
            source.chars().collect()
        };
        let mut rows = Vec::new();
        let (mut byte, mut first) = (0, 0);
        for part in source.split_inclusive('\n') {
            let line = strip_newline(part);
            let width = line.chars().count();
            rows.push(SourceLine { byte, first, width });
            byte += part.len();
            first += width + (part.len() - line.len());
        }
        Self {
            source,
            rows,
            unicode,
            kinds: Vec::new(),
            scratch: Vec::new(),
            language: Language::Unknown,
        }
    }
    /// Index a file and run a single lexical pass using its extension.
    #[must_use]
    pub fn from_file(path: &str, source: impl Into<Cow<'a, str>>) -> Self {
        Self::new(source).lexical(Language::from_path(path))
    }
    /// Original text with all whitespace and line endings.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
    /// Primary language for the caption.
    #[must_use]
    pub fn language(&self) -> Language {
        self.language
    }

    /// Count of lines, with no extra row for a trailing newline.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.rows.len()
    }
    /// Count of scalar values including all newline characters.
    #[must_use]
    pub fn char_count(&self) -> usize {
        if self.unicode.is_empty() {
            self.source.len()
        } else {
            self.unicode.len()
        }
    }
    /// Exact input for the requested line range, including any trailing
    /// line breaks. Reversed and past-end ranges produce empty text.
    #[must_use]
    pub fn lines(&self, rows: Range<usize>) -> &str {
        let Some(first) = self.rows.get(rows.start) else {
            return "";
        };
        if rows.is_empty() {
            return "";
        }
        let end = self
            .rows
            .get(rows.end)
            .map_or(self.source.len(), |r| r.byte);
        &self.source[first.byte..end]
    }
    /// A single source line, excluding newline characters.
    #[must_use]
    pub fn line(&self, row: usize) -> Option<&str> {
        self.rows.get(row)?;
        Some(strip_newline(self.lines(row..row + 1)))
    }
    /// Absolute character range for the content of one line.
    #[must_use]
    pub fn range(&self, row: usize) -> Option<Range<usize>> {
        let l = self.rows.get(row)?;
        Some(l.first..l.first + l.width)
    }
    /// Clip and overlay a batch of semantic spans. Source order may be
    /// arbitrary. Empty ranges leave the document untouched.
    pub fn apply(&mut self, spans: impl IntoIterator<Item = SemanticSpan>) {
        let length = self.char_count();
        for span in spans {
            let end = span.range.end.min(length);
            if span.range.start < end {
                if self.kinds.is_empty() {
                    self.kinds.resize(length, SyntaxKind::Plain);
                }
                self.kinds[span.range.start..end].fill(span.kind);
            }
        }
    }
    /// Classification at a source position. Invalid positions are plain.
    #[must_use]
    pub fn kind(&self, offset: usize) -> SyntaxKind {
        self.kinds.get(offset).copied().unwrap_or_default()
    }
    /// Classify the entire source with the built-in lexer.
    #[must_use]
    pub fn lexical(mut self, lang: Language) -> Self {
        self.language = lang;
        self.embedded(0..self.char_count(), lang);
        self
    }
    /// Apply an embedded language to a character range. The lexer starts
    /// with fresh state and retains comments and string state across rows.
    pub fn embedded(&mut self, range: Range<usize>, language: Language) {
        let count = self.char_count();
        let end = range.end.min(count);
        if range.start >= end {
            return;
        }
        self.kinds.resize(count, SyntaxKind::Plain);
        let mut state = LexState::default();
        self.kinds[range.start..end].fill(SyntaxKind::Plain);
        let first = self
            .rows
            .partition_point(|r| r.first <= range.start)
            .saturating_sub(1);
        for row in &self.rows[first..] {
            if row.first >= end {
                break;
            }
            let lo = range.start.max(row.first);
            let hi = end.min(row.first + row.width);
            if lo >= hi {
                continue;
            }
            let chars = if self.unicode.is_empty() {
                self.scratch.clear();
                self.scratch.extend(
                    self.source.as_bytes()[lo..hi]
                        .iter()
                        .copied()
                        .map(char::from),
                );
                &self.scratch[..]
            } else {
                &self.unicode[lo..hi]
            };
            state = crate::syntax::classify(chars, language, &mut self.kinds[lo..hi], state);
        }
    }

    /// Parse once with a compiled tree-sitter grammar.
    #[must_use]
    pub fn parsed(mut self, language: TsLanguage) -> Self {
        let mut analyzer = Analyzer::new(language);
        analyzer.set_source(self.source());
        self.kinds = analyzer.tokens();
        self.language = language.into();
        self
    }
    /// The guarded row range is entirely visible and cannot include a
    /// line ending. Choose the source representation once for the row.
    fn paint_symbols(&self, first: usize, cells: &mut [rstui_core::Cell]) {
        let range = first..first + cells.len();
        if self.unicode.is_empty() {
            for (cell, &b) in cells.iter_mut().zip(&self.source.as_bytes()[range]) {
                cell.symbol = if b.is_ascii_control() {
                    ' '
                } else {
                    char::from(b)
                };
            }
        } else {
            for (cell, &ch) in cells.iter_mut().zip(&self.unicode[range]) {
                cell.symbol = if ch.is_control() { ' ' } else { ch };
            }
        }
    }
}
fn strip_newline(line: &str) -> &str {
    line.strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line)
}

/// Pointer target. The application handles clipboard access and line actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeHit {
    /// The copy button was pressed. Get the desired slice with [`CodeBlock::copy_text`].
    Copy,
    /// A zero-based source row in the number gutter.
    Line(usize),
    /// A visible source character.
    Character {
        /// Zero-based line.
        row: usize,
        /// Zero-based position in the line.
        column: usize,
        /// Absolute character position including previous line endings.
        offset: usize,
    },
}

/// Text to copy, preserving original line endings and tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyCode {
    /// Entire document.
    All,
    /// Focused lines, or the entire source when no focus is set.
    Focus,
    /// Visible rows including columns outside the horizontal viewport.
    Visible,
}

/// A borrowed code panel with optional caption, gutter, focus and annotations.
/// All line and column indexes are zero-based. Only displayed line numbers
/// include the configured origin. Use [`Self::header`] to hide the caption.
#[derive(Debug, Clone, Copy)]
pub struct CodeBlock<'a> {
    doc: &'a CodeDocument<'a>,
    theme: Option<&'a SyntaxStyles>,
    file: &'a str,
    language: &'a str,
    top: usize,
    left: usize,
    header: bool,
    numbers: bool,
    first: u64,
    focus: Option<(usize, usize)>,
    marks: Option<&'a TextMarks>,
    style: Style,
    caption: Style,
    gutter: Style,
    selected: Style,
    muted: Style,
}

impl<'a> CodeBlock<'a> {
    /// A caption, copy affordance and line numbers around a prepared document.
    #[must_use]
    pub fn new(doc: &'a CodeDocument<'a>) -> Self {
        let language = match doc.language {
            Language::Rust => "Rust",
            Language::Python => "Python",
            Language::Go => "Go",
            Language::JavaScript => "JavaScript",
            Language::TypeScript => "TypeScript",
            Language::C => "C",
            Language::Shell => "Shell",
            Language::Markdown => "Markdown",
            Language::Json => "JSON",
            Language::Unknown => "",
        };
        Self {
            doc,
            theme: None,
            file: "",
            language,
            top: 0,
            left: 0,
            header: true,
            numbers: true,
            first: 1,
            focus: None,
            marks: None,
            style: Style::new(),
            caption: Style::new().add_modifier(Modifier::BOLD),
            gutter: Style::new().add_modifier(Modifier::DIM),
            selected: Style::new().add_modifier(Modifier::BOLD),
            muted: Style::new().add_modifier(Modifier::DIM),
        }
    }
    /// File label in the caption.
    #[must_use]
    pub fn file(mut self, label: &'a str) -> Self {
        self.file = label;
        self
    }
    /// Override the language label without changing classification.
    #[must_use]
    pub fn language(mut self, label: &'a str) -> Self {
        self.language = label;
        self
    }
    /// Choose a syntax palette at display time.
    #[must_use]
    pub fn syntax(mut self, theme: &'a SyntaxStyles) -> Self {
        self.theme = Some(theme);
        self
    }
    /// Set the base style of the code area.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }
    /// Set the title and line number styles.
    #[must_use]
    pub fn chrome(mut self, caption: Style, gutter: Style) -> Self {
        self.caption = caption;
        self.gutter = gutter;
        self
    }
    /// Show or hide the header, including its copy affordance.
    #[must_use]
    pub fn header(mut self, show: bool) -> Self {
        self.header = show;
        self
    }
    /// Show or hide the line number gutter.
    #[must_use]
    pub fn numbers(mut self, show: bool) -> Self {
        self.numbers = show;
        self
    }
    /// Set the displayed number of the first source line.
    #[must_use]
    pub fn first_number(mut self, first: u64) -> Self {
        self.first = first;
        self
    }
    /// Set a vertical offset in rows and horizontal offset in source characters.
    #[must_use]
    pub fn scroll(mut self, row: usize, column: usize) -> Self {
        self.top = row;
        self.left = column;
        self
    }
    /// Emphasize the half-open row range and dim its context.
    #[must_use]
    pub fn focus(mut self, rows: Range<usize>) -> Self {
        let end = rows.end.min(self.doc.line_count());
        self.focus = (rows.start < end).then_some((rows.start, end));
        self
    }
    /// Patches for focused lines and their surrounding context.
    #[must_use]
    pub fn focus_styles(mut self, inside: Style, outside: Style) -> Self {
        self.selected = inside;
        self.muted = outside;
        self
    }
    /// Apply indexed character and line annotations after syntax and focus.
    #[must_use]
    pub fn marks(mut self, marks: &'a TextMarks) -> Self {
        self.marks = Some(marks);
        self
    }
    fn body(self, area: Rect) -> Rect {
        let dy = u16::from(self.header).min(area.height);
        Rect::new(
            area.x,
            area.y.saturating_add(dy),
            area.width,
            area.height - dy,
        )
    }
    fn rail(self) -> LineNumberGutter<'a> {
        let rows = self.doc.line_count();
        let last = self.first.saturating_add(rows.saturating_sub(1) as u64);
        let width = last.checked_ilog10().unwrap_or_default() + 1;
        LineNumberGutter::new(
            self.first.saturating_add(self.top as u64),
            rows.saturating_sub(self.top),
        )
        .min_number_width(width as u16)
        .style(self.gutter)
    }
    /// Code viewport after reserving the caption and number gutter.
    #[must_use]
    pub fn inner(self, area: Rect) -> Rect {
        let body = self.body(area);
        if self.numbers {
            self.rail().inner(body)
        } else {
            body
        }
    }
    fn copy_button(self, area: Rect) -> Option<Rect> {
        (self.header && area.height > 0 && area.width >= 6)
            .then(|| Rect::new(area.right() - 6, area.y, 6, 1))
    }
    /// Borrow the original content without allocating or copying to the OS.
    #[must_use]
    pub fn copy_text(self, area: Rect, scope: CopyCode) -> &'a str {
        match scope {
            CopyCode::All => self.doc.source(),
            CopyCode::Focus => self
                .focus
                .map_or_else(|| self.doc.source(), |(s, e)| self.doc.lines(s..e)),
            CopyCode::Visible => {
                let inner = self.inner(area);
                if inner.is_empty() {
                    return "";
                }
                self.doc
                    .lines(self.top..self.top.saturating_add(usize::from(inner.height)))
            }
        }
    }
    /// Map an absolute pointer position through both scroll offsets.
    #[must_use]
    pub fn hit_test(self, area: Rect, point: Position) -> Option<CodeHit> {
        if !area.contains(point) {
            return None;
        }
        if self.header && point.y == area.y {
            return self
                .copy_button(area)
                .filter(|r| r.contains(point))
                .map(|_| CodeHit::Copy);
        }
        let inner = self.inner(area);
        let row = self.top.checked_add(usize::from(point.y - inner.y))?;
        let span = self.doc.range(row)?;
        if point.x < inner.x {
            return Some(CodeHit::Line(row));
        }
        let column = self.left.checked_add(usize::from(point.x - inner.x))?;
        (column < span.len()).then(|| CodeHit::Character {
            row,
            column,
            offset: span.start + column,
        })
    }

    fn render_header(self, area: Rect, buf: &mut Buffer) {
        let button = self.copy_button(area);
        let end = button.map_or_else(|| area.right(), |r| r.x);
        let sep = if self.file.is_empty() || self.language.is_empty() {
            ""
        } else {
            " · "
        };
        let title = self
            .file
            .chars()
            .chain(sep.chars())
            .chain(self.language.chars());
        let style = self.style.patch(self.caption);
        let clip = area.intersection(buf.area());
        if clip.is_empty() || clip.y != area.y {
            return;
        }
        let mut chars = title.skip(usize::from(clip.x - area.x));
        for (x, cell) in (clip.x..clip.right()).zip(buf.row_slice_mut(area.y, clip.x..clip.right()))
        {
            let c = if x >= end {
                char::from(b"[Copy]"[usize::from(x - end)])
            } else {
                chars.next().unwrap_or(' ')
            };
            cell.symbol = if c.is_control() { ' ' } else { c };
            cell.apply_style(style);
        }
    }
}

impl Widget for CodeBlock<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        if self.header {
            self.render_header(area, buf);
        }
        let body = self.body(area);
        buf.set_style(body, self.style);
        let inner = self.inner(area);
        if self.numbers {
            self.rail().render(body, buf);
        }
        let clip = inner.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let Some(left) = self.left.checked_add(usize::from(clip.x - inner.x)) else {
            return;
        };
        // Resolve token colors once per frame. Kinds stay independent
        // of the active theme and can be reused after a palette change.
        let colors = self.theme.filter(|_| !self.doc.kinds.is_empty()).map(|t| {
            use SyntaxKind::*;
            let kinds = [
                Plain,
                Keyword,
                String,
                Number,
                Comment,
                Function,
                Type,
                Constant,
                Variable,
                Operator,
                Punctuation,
                Attribute,
                Namespace,
            ];
            let mut palette = [Style::new(); Namespace as usize + 1];
            for kind in kinds {
                palette[kind as usize] = kind.style(t);
            }
            let plain = palette
                .iter()
                .all(|s| s.bg.is_none() && s.add_modifier.is_empty() && s.sub_modifier.is_empty());
            (palette, plain)
        });
        let mut painted = 0;
        for y in clip.y..clip.bottom() {
            let Some(row) = self.top.checked_add(usize::from(y - inner.y)) else {
                break;
            };
            let Some(line) = self.doc.rows.get(row) else {
                break;
            };
            painted += 1;
            let len = (line.width.saturating_sub(left)).min(usize::from(clip.width));
            if len == 0 {
                continue;
            }
            let cells = buf.row_slice_mut(y, clip.x..clip.x + len as u16);
            let first = line.first + left;
            self.doc.paint_symbols(first, cells);
            if let Some((palette, plain)) = &colors {
                let kinds = &self.doc.kinds[first..first + len];
                if *plain {
                    for (cell, &kind) in cells.iter_mut().zip(kinds) {
                        if let Some(fg) = palette[kind as usize].fg {
                            cell.fg = fg;
                        }
                    }
                } else {
                    for (cell, &kind) in cells.iter_mut().zip(kinds) {
                        cell.apply_style(palette[kind as usize]);
                    }
                }
            }
        }
        let Some(first) = self.top.checked_add(usize::from(clip.y - inner.y)) else {
            return;
        };
        // Apply each contiguous focus band once, after the theme, so
        // focus styles can override syntax and extend into the gutter.
        if let Some((a, b)) = self.focus {
            let boundary = |n: usize| n.saturating_sub(first).min(usize::from(painted)) as u16;
            let (start, end) = (boundary(a), boundary(b));
            let mut apply = |from: u16, to: u16, style| {
                if from < to {
                    buf.set_style(
                        Rect::new(body.x, clip.y + from, body.width, to - from),
                        style,
                    );
                }
            };
            apply(0, start, self.muted);
            apply(start, end, self.selected);
            apply(end, painted, self.muted);
        }
        if let Some(marks) = self.marks {
            marks.paint(
                Rect::new(clip.x, clip.y, clip.width, painted),
                first,
                left,
                buf,
            );
        }
    }
}

impl From<TsLanguage> for Language {
    fn from(language: TsLanguage) -> Self {
        match language {
            #[cfg(feature = "rust")]
            TsLanguage::Rust => Language::Rust,
            #[cfg(feature = "python")]
            TsLanguage::Python => Language::Python,
            #[cfg(feature = "javascript")]
            TsLanguage::JavaScript => Language::JavaScript,
            #[cfg(feature = "typescript")]
            TsLanguage::TypeScript => Language::TypeScript,
            #[cfg(feature = "go")]
            TsLanguage::Go => Language::Go,
            #[cfg(feature = "c")]
            TsLanguage::C => Language::C,
            #[cfg(feature = "json")]
            TsLanguage::Json => Language::Json,
            #[cfg(feature = "markdown")]
            TsLanguage::Markdown => Language::Markdown,
        }
    }
}

#[cfg(test)]
mod tests;
