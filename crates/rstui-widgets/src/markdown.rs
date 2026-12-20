//! [`Markdown`] — a read-only widget that renders a CommonMark-ish subset of
//! markdown into the styled-text model, terminal-width aware.
//!
//! # Why a hand-written parser
//!
//! rstui is deliberately dependency-free below the backend (see
//! [ADR 0002](https://github.com/andymac4182/rstui/blob/main/docs/adr/0002-widget-crate-boundary.md)
//! §4: a widget that pulls a transitive dependency is feature-gated, and an
//! own-crate split is reserved for *heavy, optional, conceptually alien*
//! engines — never pre-emptively). A markdown *grammar* is none of those: the
//! subset real terminal docs need (headings, emphasis, code, quotes, lists,
//! rules) is a few hundred lines of line-oriented scanning, the same way
//! [`Paragraph`](crate::Paragraph)'s wrap composer is hand-written rather than
//! pulling a text-layout crate. So `Markdown` is a plain
//! [`Widget`] module here, zero new dependencies.
//!
//! # Supported syntax
//!
//! - ATX headings `#`…`######` (rendered bold, brighter per level)
//! - paragraphs with soft line-join and word wrap to the area width
//! - inline **strong** (`**`/`__`), *emphasis* (`*`/`_`),
//!   `` `code` ``, and backslash escapes
//! - fenced code blocks (``` ``` ``` / `~~~`); the info string's language is
//!   shown as a dim caption and the code gets a deterministic,
//!   dependency-free generic syntax highlight (strings/numbers/comments/a
//!   keyword core), drawn on a filled background and never reflowed
//! - block quotes (`>`), nesting recursively, drawn with a `│ ` rail
//! - bullet (`-`/`*`/`+`) and ordered (`1.`/`1)`) lists, including nested
//!   lists and multi-line items via indentation
//! - thematic breaks (`---`/`***`/`___`)
//! - GFM pipe tables with a `:`-aligned delimiter row, drawn as a
//!   width-fitted box-drawing grid with per-column alignment
//! - `[text](href)` links and `<autolink>`s: the label is styled and the
//!   targets are exposed in reading order by [`Markdown::links`] (the
//!   [`Link`] activation registry), keeping the href out of the
//!   rendered glyphs; [`Markdown::focused_link`] highlights one for keyboard
//!   focus and [`Markdown::link_at`] / [`Markdown::link_regions`] give the
//!   deterministic screen geometry for mouse clicks — the full
//!   registry → focus/click → activation loop, all in-stream (no runtime
//!   geometry coupling needed)
//! - `![alt](src)` images — terminals can't show the bitmap, so the alt text
//!   stands in for it, distinctly styled (and itself inline-parsed)
//! - 4-space **indented code blocks** (kept verbatim, like fenced code)
//! - **setext headings** (`===` → H1, `---` → H2 underline), disambiguated
//!   from thematic breaks and list markers
//! - **HTML passthrough** (terminal-appropriate): named/numeric entities are
//!   decoded, comments removed, `<b>/<strong>/<i>/<em>/<code>` mapped to their
//!   markdown styling, `<br>` is a hard line break, and every other tag is
//!   stripped with its text kept
//! - **reference-style links/images** — full `[text][label]`, collapsed
//!   `[text][]`, and shortcut `[text]` (and their `![…]` forms) resolved
//!   against `[label]: dest "title"` definitions (document-scoped, not
//!   rendered, fence-aware)
//! - **loose vs tight lists** — a blank line between items (or a multi-block
//!   item) renders inter-item spacer rows; a tight list stays compact
//!
//! The documentation extensions include [`Frontmatter`], [`Callout`],
//! `~~strikethrough~~`, [`DocumentTask`] checkboxes and footnote links
//! with [`DocumentCursor`] return history. [`Markdown::prepare_examples`]
//! groups chapters or fenced files under an [`ExampleTabs`] strip.
//!
//! Rendering is deterministic and width-aware: the same source and area always
//! produce the same cells, so output is snapshot-testable through
//! [`Buffer`] exactly like every other widget.
//!
//! # Example
//!
//! ```
//! use rstui_core::{Buffer, Position, Rect, Widget};
//! use rstui_widgets::Markdown;
//!
//! let mut buf = Buffer::empty(Rect::new(0, 0, 12, 3));
//! Markdown::new("# Title\n\nbody **bold**").render(buf.area(), &mut buf);
//!
//! assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'T'); // heading
//! // Row 1 is the blank spacer that separates blocks; the paragraph is row 2.
//! assert_eq!(buf.get(Position::new(0, 2)).unwrap().symbol, 'b');
//! ```

use std::borrow::Cow;
use std::rc::Rc;

mod compact;
mod document;
mod examples;
mod extensions;
pub use examples::{ExampleHit, ExampleMode, ExampleTabs, MarkdownExamples};
pub use extensions::{Callout, DocumentTask, Frontmatter};
mod outline;
use crate::block::Block;
use crate::diagram_cache::DiagramCache;
use crate::json_canvas::JsonCanvas;
use crate::link::Link;
use crate::markdown_cache::MarkdownCache;
use crate::mermaid::Mermaid;
use crate::structurizr::Structurizr;
use document::Navigation;
pub use document::{DocumentBlock, DocumentKind, DocumentView, Heading, MarkdownDocument};
pub use outline::{DocumentCursor, DocumentOutline, DocumentPosition};
use rstui_core::{Alignment, Buffer, Color, Line, Modifier, Position, Rect, Span, Style, Widget};

/// The styles [`Markdown`] applies to each kind of element.
///
/// Every field is a *patch* layered over the widget base style (itself layered
/// over the framing [`Block`] fill), so an unset color or modifier falls
/// through rather than overriding the surrounding theme — the same
/// [`Style::patch`](rstui_core::Style) cascade the text model uses. Construct
/// the tuned terminal default with [`MarkdownTheme::default`] and override only
/// the fields you care about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarkdownTheme {
    /// Applied to every heading level (e.g. bold). Per-level color is added on
    /// top from [`heading_colors`](Self::heading_colors).
    pub heading: Style,
    /// Foreground color for heading levels 1..=6 (index `level - 1`); levels
    /// past the array reuse the last entry.
    pub heading_colors: [Color; 6],
    /// Inline `` `code` `` and fenced code block content.
    pub code: Style,
    /// `**strong**` emphasis.
    pub strong: Style,
    /// `*emphasis*`.
    pub emphasis: Style,
    /// The `│ ` rail drawn down the left of a block quote, and the quoted text.
    pub quote: Style,
    /// The bullet/number marker that leads a list item.
    pub marker: Style,
    /// The `─` glyphs of a thematic break.
    pub rule: Style,
    /// A `[text](href)` / autolink label. The href is kept out of the render
    /// (retrieve it via [`Markdown::links`]); only the label is shown, styled.
    pub link: Style,
    /// The label of the link at [`Markdown::focused_link`] — patched over
    /// [`link`](Self::link) so the focused reference reads as selected (the
    /// same "selection bar" idea [`List`](crate::List) uses, for links).
    pub link_focused: Style,
    /// An `![alt](src)` image's substitute text (terminals can't show the
    /// bitmap, so the alt text stands in for it, distinctly styled).
    pub image: Style,
    /// The dim language caption above a fenced code block (its info string).
    pub code_lang: Style,
    /// Generic syntax accents inside a code block, patched over [`code`](Self::code):
    /// string literals.
    pub code_string: Style,
    /// …numeric literals.
    pub code_number: Style,
    /// …line/block comments.
    pub code_comment: Style,
    /// …a common cross-language keyword core.
    pub code_keyword: Style,
}

impl Default for MarkdownTheme {
    fn default() -> Self {
        Self {
            heading: Style::new().add_modifier(Modifier::BOLD),
            heading_colors: [
                Color::Cyan,
                Color::Cyan,
                Color::Blue,
                Color::Blue,
                Color::Magenta,
                Color::Magenta,
            ],
            code: Style::new().fg(Color::Yellow),
            strong: Style::new().add_modifier(Modifier::BOLD),
            emphasis: Style::new().add_modifier(Modifier::ITALIC),
            quote: Style::new().fg(Color::Green),
            marker: Style::new().fg(Color::Cyan),
            rule: Style::new().fg(Color::DarkGray),
            link: Style::new()
                .fg(Color::Cyan)
                .add_modifier(Modifier::UNDERLINED),
            link_focused: Style::new().add_modifier(Modifier::REVERSED),
            image: Style::new()
                .fg(Color::Magenta)
                .add_modifier(Modifier::ITALIC),
            code_lang: Style::new()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::ITALIC),
            code_string: Style::new().fg(Color::Green),
            code_number: Style::new().fg(Color::Magenta),
            code_comment: Style::new()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::ITALIC),
            code_keyword: Style::new().fg(Color::Blue),
        }
    }
}

impl MarkdownTheme {
    /// The foreground color for a 1-based heading `level`, clamped to the
    /// configured palette.
    fn heading_color(&self, level: u8) -> Color {
        let idx = (level.max(1) as usize - 1).min(self.heading_colors.len() - 1);
        self.heading_colors[idx]
    }
}

/// A read-only markdown view: parses its source once at render time and draws
/// the supported subset into the area, width-aware and deterministic.
///
/// The source is a [`Cow<str>`](std::borrow::Cow) (a literal borrows, a
/// `String` is owned). Parsing produces owned display lines, so the rendered
/// spans are independent of the source lifetime. An optional framing
/// [`Block`], a base [`Style`] that also fills the content area, a vertical
/// scroll offset, and a [`MarkdownTheme`] are the only knobs — everything else
/// is derived from the markdown.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Position, Rect, Widget};
/// use rstui_widgets::{Block, Markdown};
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 14, 4));
/// Markdown::new("- one\n- two")
///     .block(Block::bordered())
///     .render(buf.area(), &mut buf);
///
/// // Framed, with a bullet marker inside the border.
/// assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, '┌');
/// assert_eq!(buf.get(Position::new(1, 1)).unwrap().symbol, '•');
/// ```
#[derive(Debug, Clone)]
pub struct Markdown<'a> {
    source: Cow<'a, str>,
    block: Option<Block<'a>>,
    style: Style,
    scroll: usize,
    theme: MarkdownTheme,
    focused_link: Option<usize>,
    diagrams: bool,
    diagram_cache: Option<&'a DiagramCache>,
    cache: Option<&'a MarkdownCache>,
    opaque: bool,
    streaming: bool,
}

/// Where a link's label landed on screen, returned by
/// [`Markdown::link_regions`].
///
/// `index` is the key into [`Markdown::links`] (the activation registry);
/// `rect` is the cells the label occupies. A label that soft-wraps yields one
/// [`LinkRegion`] per occupied row, all sharing the same `index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRegion {
    /// The link's position in [`Markdown::links`].
    pub index: usize,
    /// The screen rectangle (one row tall) the label covers.
    pub rect: Rect,
}

impl<'a> Markdown<'a> {
    /// A markdown view of `source` with the default theme, no block, no scroll.
    pub fn new(source: impl Into<Cow<'a, str>>) -> Self {
        Self {
            source: source.into(),
            block: None,
            style: Style::new(),
            scroll: 0,
            theme: MarkdownTheme::default(),
            focused_link: None,
            diagrams: false,
            diagram_cache: None,
            cache: None,
            opaque: false,
            streaming: false,
        }
    }

    /// Own the entire inner rectangle, including blank cells.
    /// Defaults to `false` so content beneath the widget shows through.
    /// With a [`MarkdownCache`] or [`RenderCache`](crate::RenderCache)
    /// this reuses up to one viewport of painted cells (262,144 cells max).
    /// Supply a background through [`style`](Self::style) or the block.
    #[must_use]
    pub fn opaque(mut self, opaque: bool) -> Self {
        self.opaque = opaque;
        self
    }

    /// Prefer borrowed rendering of short, frequently changing bodies.
    /// Suitable for an in-progress message or a live command preview. The
    /// shared [`crate::RenderCache`] normally retains entire sources for
    /// repeated draws. While streaming, supported paragraphs, headings and
    /// fenced code up to 2,048 UTF-8 bytes bypass that cache. Longer inputs
    /// and richer documents use the normal path. An explicit [`Self::cache`]
    /// always takes precedence.
    #[must_use]
    pub fn streaming(mut self, enabled: bool) -> Self {
        self.streaming = enabled;
        self
    }

    /// Frames the document in `block`; content renders into
    /// [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`] beneath the theme cascade. It also fills the
    /// content area so a background covers the whole region.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Skips the first `offset` composed (post-wrap) rows: the vertical scroll
    /// position for a document taller than its area.
    #[must_use]
    pub fn scroll(self, offset: u16) -> Self {
        self.scroll_rows(usize::from(offset))
    }

    /// Skip composed rows in a document of any length.
    #[must_use]
    pub fn scroll_rows(mut self, offset: usize) -> Self {
        self.scroll = offset;
        self
    }

    /// Replaces the [`MarkdownTheme`].
    #[must_use]
    pub fn theme(mut self, theme: MarkdownTheme) -> Self {
        self.theme = theme;
        self
    }

    /// Highlights the link at this index into [`links`](Self::links) with the
    /// theme's [`link_focused`](MarkdownTheme::link_focused) style.
    ///
    /// A pure projection of caller-owned focus, exactly like
    /// [`Checkbox`](crate::Checkbox)'s `focused`: the app owns which link is
    /// focused (cycling it with Tab/arrows over the `links()` registry) and
    /// the reducer turns Enter into a
    /// [`LinkActivation`](crate::link::LinkActivation). An out-of-range index
    /// simply highlights nothing — a caller-owned number never panics.
    #[must_use]
    pub fn focused_link(mut self, index: usize) -> Self {
        self.focused_link = Some(index);
        self
    }

    /// Renders a fenced ```` ```mermaid ````, ```` ```structurizr ````, or
    /// ```` ```canvas ```` block as the diagram it describes — rasterised
    /// inline into the document flow by the matching [`Mermaid`] /
    /// [`Structurizr`] / [`JsonCanvas`] widget — instead of as a verbatim
    /// code block.
    ///
    /// Off by default, so `Markdown::new(src)` stays byte-identical: this is
    /// a purely additive opt-in. A non-diagram fence (```` ```rust ````, a
    /// bare ```` ``` ````) is untouched, and an unparseable diagram degrades
    /// to its renderer's own visible placeholder, never a panic — the same
    /// total, deterministic projection `rstui_ai::stream_markdown` uses to
    /// put a Mermaid diagram inside streamed agent prose. The recognised
    /// info strings are `mermaid`/`mmd`, `structurizr`/`c4`/`dsl`/`workspace`,
    /// and `canvas`/`jsoncanvas`.
    #[must_use]
    pub fn diagrams(mut self, on: bool) -> Self {
        self.diagrams = on;
        self
    }

    /// Attaches a caller-owned [`DiagramCache`] so each embedded diagram is
    /// rasterised **once per `(source, width)`** instead of every frame.
    ///
    /// Re-parsing a diagram DSL and re-running its layout engine is a
    /// `widget/markdown/render`-class cost *per diagram* — far more than the
    /// cheap prose re-wrap immediate mode assumes — so a screen that embeds
    /// diagrams *and* animates pays it every idle frame and stutters. The
    /// cache memoises the rasterised rows (the fence body is immutable, so
    /// they are a pure function of `(source, width)`): the first frame at a
    /// width misses and computes them on the unchanged path; every later
    /// frame is an `O(1)` lookup. A hit and a miss produce **byte-identical**
    /// lines (gate-enforced), and with no cache attached the widget is
    /// exactly as before — the UI-1/MD-1 caller-owned-cache model
    /// ([ADR 0012](https://github.com/andymac4182/rstui/blob/main/docs/composition.md)),
    /// the [`diagram_cache`](crate::diagram_cache) module. No effect unless
    /// [`diagrams(true)`](Self::diagrams) is also set.
    #[must_use]
    pub fn diagram_cache(mut self, cache: &'a DiagramCache) -> Self {
        self.diagram_cache = Some(cache);
        self
    }

    /// Attaches a caller-owned [`MarkdownCache`] so the **whole document**
    /// is parsed + laid out **once per `(source, width, focused-link,
    /// diagrams, theme)`** instead of every frame.
    ///
    /// Rendering and [measuring](Self::line_count) reuse cached rows by
    /// reference. [`lines`](Self::lines) still returns an independent owned
    /// copy. The model owns the cache across frames
    /// ([ADR 0025](https://github.com/andymac4182/rstui/blob/main/docs/adr/0025-caller-owned-line-cache.md),
    /// [`markdown_cache`](crate::markdown_cache)).
    #[must_use]
    pub fn cache(mut self, cache: &'a MarkdownCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Parses the source and lays it out to display rows for a content area
    /// `width` columns wide. Returns independent owned rows. For scroll math,
    /// use [`line_count`](Self::line_count) to avoid copying cached rows.
    ///
    /// `width` of zero yields no rows.
    #[must_use]
    pub fn lines(&self, width: u16) -> Vec<Line<'static>> {
        match self.cached_lines(width) {
            Some(rows) => rows.to_vec(),
            None => self.layout_lines(width),
        }
    }

    /// Counts display rows at `width` for a scroll limit or scrollbar.
    /// With a [cache](Self::cache), this reads the cached slice length
    /// without cloning any lines. Zero width yields zero rows.
    #[must_use]
    pub fn line_count(&self, width: u16) -> usize {
        if self.is_plain_row(width) {
            return 1;
        }
        match self.cached_lines(width) {
            Some(rows) => rows.len(),
            None => {
                compact::layout(self, width, None).unwrap_or_else(|| self.layout_lines(width).len())
            }
        }
    }

    // A single short, unindented word sequence cannot contain markup.
    // Keep the parser for punctuation, line breaks, whitespace trimming,
    // non-ASCII input and caller-supplied caches (which track hits).
    fn is_plain_row(&self, width: u16) -> bool {
        self.cache.is_none()
            && !self.source.is_empty()
            && self.source.len() <= usize::from(width)
            && !self.source.starts_with(' ')
            && !self.source.ends_with(' ')
            && self
                .source
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b' ')
    }

    fn cached_lines(&self, width: u16) -> Option<Rc<[Line<'static>]>> {
        self.with_cache(width, |_, rows| rows)
    }

    fn with_cache<R>(
        &self,
        width: u16,
        use_rows: impl FnOnce(&MarkdownCache, Rc<[Line<'static>]>) -> R,
    ) -> Option<R> {
        if width == 0 {
            return None;
        }
        let scoped;
        let cache = match self.cache {
            Some(cache) => cache,
            None => {
                if self.streaming && compact::supported(self) {
                    return None;
                }
                scoped = crate::RenderCache::resource::<MarkdownCache>()?;
                &scoped
            }
        };
        #[cfg(feature = "cache-stats")]
        let mut hit = true;
        let rows = cache.resolve(
            &self.source,
            width,
            self.focused_link,
            self.diagrams,
            &self.theme,
            || {
                #[cfg(feature = "cache-stats")]
                {
                    hit = false;
                }
                self.layout_lines(width)
            },
        );
        #[cfg(feature = "cache-stats")]
        if self.cache.is_none() {
            crate::RenderCache::record(|stats| &mut stats.markdown, hit);
        }
        Some(use_rows(cache, rows))
    }

    fn layout_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.layout(width, &mut Vec::new(), None)
    }

    fn layout(
        &self,
        width: u16,
        links: &mut Vec<Link<'static>>,
        mut navigation: Option<&mut Navigation>,
    ) -> Vec<Line<'static>> {
        if width == 0 {
            return Vec::new();
        }
        let (defs, src) = collect_defs(self.source.as_ref());
        let mut index = navigation
            .as_deref_mut()
            .map(|nav| document::SourceIndex::new(&self.source, nav));
        let blocks = blocks_indexed(
            &src,
            links,
            self.focused_link,
            &self.theme,
            &defs,
            index.as_mut(),
        );
        let mut rows = Vec::new();
        let mut context = LayoutContext {
            theme: &self.theme,
            diagrams: self.diagrams,
            cache: self.diagram_cache,
            navigation,
        };
        layout_blocks(
            &blocks,
            width as usize,
            true,
            &mut context,
            (0, 0),
            &mut rows,
        );
        rows
    }

    fn inner(&self, area: Rect) -> Rect {
        self.block.as_ref().map_or(area, |b| b.inner(area))
    }

    /// The document's links, in reading order — the activation registry.
    ///
    /// The index into this list is the focus key: a host tracks a focused
    /// index in its own state (the [`FocusRing`](rstui_core::FocusRing) /
    /// [`List`](crate::List) selection shape), and the reducer turns Enter or
    /// a click into a [`LinkActivation`](crate::link::LinkActivation) via
    /// [`Link::activate`](crate::Link::activate). Width-independent, so it can
    /// be called once per frame regardless of layout.
    #[must_use]
    pub fn links(&self) -> Vec<Link<'static>> {
        document_links(self.source.as_ref())
    }

    /// Link rectangles in screen coordinates with the same block, width
    /// and scroll as rendering. Use a prepared document for repeated queries.
    #[must_use]
    pub fn link_regions(&self, area: Rect) -> Vec<LinkRegion> {
        let inner = self.inner(area);
        if inner.is_empty() {
            return Vec::new();
        }
        self.prepare(inner.width)
            .link_regions(inner, self.scroll)
            .collect()
    }

    /// The registry index of the link whose label covers `position` (screen
    /// coordinates, the same `area` passed to [`render`](Widget::render)), or
    /// `None`.
    ///
    /// The mouse half of activation as a raw index. Prefer
    /// [`link_activation_at`](Self::link_activation_at), which returns the
    /// resolved [`LinkActivation`](crate::link::LinkActivation) in one call
    /// (no caller-side index/`links()` desync).
    #[must_use]
    pub fn link_at(&self, position: Position, area: Rect) -> Option<usize> {
        let inner = self.inner(area);
        if !inner.contains(position) {
            return None;
        }
        self.prepare(inner.width)
            .link_at(position, inner, self.scroll)
    }

    /// Resolve a click `position` straight to the
    /// [`LinkActivation`](crate::link::LinkActivation) (index + owned `href`)
    /// it activates, or `None` for plain text / outside.
    ///
    /// This is the one call a reducer needs for clickable links — the
    /// immediate-mode equivalent of Textual's per-span click meta: the
    /// hit-test and the `href` are taken from the *same* parse of the same
    /// immutable source, so a stale index or a `link_at`/`links()` mismatch
    /// (the foot-gun the raw [`link_at`](Self::link_at) + `links()[i]` pattern
    /// invites) is structurally impossible.
    ///
    /// ```
    /// use rstui_core::{Position, Rect};
    /// use rstui_widgets::Markdown;
    /// let md = Markdown::new("see [docs](https://rstui.dev) here");
    /// let area = Rect::new(0, 0, 40, 3);
    /// if let Some(act) = md.link_activation_at(Position::new(6, 0), area) {
    ///     assert_eq!(act.href, "https://rstui.dev");
    /// }
    /// ```
    #[must_use]
    pub fn link_activation_at(
        &self,
        position: Position,
        area: Rect,
    ) -> Option<crate::link::LinkActivation> {
        let inner = self.inner(area);
        if !inner.contains(position) {
            return None;
        }
        let doc = self.prepare(inner.width);
        let index = doc.link_at(position, inner, self.scroll)?;
        Some(doc.links()[index].activate(index))
    }
}

impl Widget for Markdown<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let inner = self.inner(area);
        if let Some(b) = &self.block {
            if self.opaque {
                b.render_around(area, inner, buf);
            } else {
                b.render_ref(area, buf);
            }
        }
        if inner.is_empty() {
            return;
        }
        if self.opaque {
            let mut base = rstui_core::Cell::EMPTY;
            if let Some(block) = &self.block {
                base.apply_style(block.fill_style());
            }
            base.apply_style(self.style);
            if self
                .with_cache(inner.width, |cache, rows| {
                    cache.window.paint(&rows, self.scroll, inner, buf, base)
                })
                .unwrap_or(false)
            {
                return;
            }
            let clip = inner.intersection(buf.area());
            for y in clip.top()..clip.bottom() {
                buf.row_slice_mut(y, clip.left()..clip.right()).fill(base);
            }
        }
        // A block already filled its whole interior. Apply any extra
        // base patch exactly once, including padding below the final line.
        if !self.opaque
            && self
                .block
                .as_ref()
                .is_none_or(|b| b.fill_style() != self.style)
        {
            buf.set_style(inner, self.style);
        }

        if self.is_plain_row(inner.width) {
            if self.scroll == 0 {
                Line::render_spans(&[Span::raw(self.source.as_ref())], inner, buf, Style::new());
            }
            return;
        }
        let cached = self.cached_lines(inner.width);
        let fresh;
        let rows = match cached.as_deref() {
            Some(rows) => rows,
            None => {
                if compact::layout(&self, inner.width, Some((inner, buf))).is_some() {
                    return;
                }
                fresh = self.layout_lines(inner.width);
                &fresh
            }
        };
        paint_rows(rows, self.scroll, inner, buf);
    }
}

fn paint_rows(rows: &[Line<'_>], scroll: usize, area: Rect, buf: &mut Buffer) {
    let top = area.top().max(buf.area().top());
    let bottom = area.bottom().min(buf.area().bottom());
    let first = scroll.saturating_add(usize::from(top - area.top()));
    if let Some(visible) = rows.get(first..) {
        for (y, line) in (top..bottom).zip(visible) {
            let row = Rect::new(area.x, y, area.width, 1);
            line.render_with_style(row, buf, Style::new());
        }
    }
}

// ---------------------------------------------------------------------------
// Block model
// ---------------------------------------------------------------------------

/// One parsed top-level construct. Inline text is already resolved to styled
/// [`Span`]s; layout (wrapping, prefixes, rails) happens in [`layout_blocks`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum MdBlock {
    Heading {
        level: u8,
        spans: Inline,
    },
    Paragraph(Inline),
    Code {
        lines: Vec<String>,
        /// The fenced info string's first word (the language), or empty for
        /// an indented code block / a bare fence.
        lang: String,
    },
    Quote(Option<Callout>, Vec<MdBlock>),
    Footnote {
        key: String,
        body: Inline,
    },
    List {
        ordered: bool,
        start: u64,
        items: Vec<MdItem>,
        /// A *loose* list (a blank line between items, or a multi-block item)
        /// renders a blank spacer row between items; a tight list does not.
        loose: bool,
    },
    /// A GFM pipe table: per-column [`Alignment`] from the delimiter row, a
    /// header row, then body rows. Each cell is already inline-parsed spans.
    Table {
        aligns: Vec<Alignment>,
        header: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MdItem {
    blocks: Vec<MdBlock>,
    task: Option<TaskMarker>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TaskMarker {
    checked: bool,
    line: usize,
    column: usize,
    byte: Option<usize>,
}

/// Splits `src` into [`MdBlock`]s, discarding links and focus — a test-only
/// convenience over [`blocks_into`] (the render path threads links/focus, so
/// this thin wrapper is exercised solely by the block-shape unit tests).
#[cfg(test)]
fn parse_blocks(src: &str) -> Vec<MdBlock> {
    let (defs, src) = collect_defs(src);
    blocks_into(
        &src,
        &mut Vec::new(),
        None,
        &MarkdownTheme::default(),
        &defs,
    )
}

/// Every `[text](href)` / autolink in `src`, in reading order — the registry
/// [`Markdown::links`] exposes for focus and activation. Labels/hrefs are
/// theme-independent, so the default theme is fine here.
fn document_links(src: &str) -> Vec<Link<'static>> {
    let (defs, src) = collect_defs(src);
    let mut links = Vec::new();
    blocks_into(&src, &mut links, None, &MarkdownTheme::default(), &defs);
    links
}

/// Builds the spans for `text`, appending its links to `links` (so
/// `links.len()` is the running document index) and flagging the one at
/// `focused` for the focus style. Inline styling uses the supplied `theme`
/// so a custom [`MarkdownTheme`] actually reaches code/emphasis/link spans.
fn inline(
    text: &str,
    links: &mut Vec<Link<'static>>,
    focused: Option<usize>,
    theme: &MarkdownTheme,
    defs: &LinkDefs,
) -> Inline {
    let (spans, mut found) = inline_spans_and_links(text, links.len(), focused, theme, defs);
    links.append(&mut found);
    spans
}

/// Splits `src` into [`MdBlock`]s, appending links to `links` in reading
/// order. Line-oriented, single pass, no lookahead beyond fence/list
/// continuation scanning.
fn blocks_into(
    src: &str,
    links: &mut Vec<Link<'static>>,
    focused: Option<usize>,
    theme: &MarkdownTheme,
    defs: &LinkDefs,
) -> Vec<MdBlock> {
    blocks_indexed(src, links, focused, theme, defs, None)
}

fn blocks_indexed(
    src: &str,
    links: &mut Vec<Link<'static>>,
    focused: Option<usize>,
    theme: &MarkdownTheme,
    defs: &LinkDefs,
    mut index: Option<&mut document::SourceIndex<'_>>,
) -> Vec<MdBlock> {
    let lines: Vec<&str> = src
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        if let Some(index) = index.as_deref_mut() {
            index.boundary(&mut out, &lines, i);
        }
        if i == lines.len() {
            break;
        }
        let line = lines[i];
        let trimmed = line.trim_start();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if let Some((fence, info)) = fence_open(trimmed) {
            i += 1;
            let mut body = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                if fence_close(l.trim_start(), fence) {
                    i += 1;
                    break;
                }
                body.push(l.to_owned());
                i += 1;
            }
            let lang = info.split_whitespace().next().unwrap_or("").to_owned();
            out.push(MdBlock::Code { lines: body, lang });
            continue;
        }

        // Indented code block: ≥4 leading spaces at block start. Checked
        // before thematic/heading/quote/list so a 4-space indent makes those
        // literal code (CommonMark), and exactly 4 spaces are stripped so the
        // code keeps its own relative indentation.
        if line.len() - trimmed.len() >= 4 {
            let mut body = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    body.push(String::new());
                    i += 1;
                } else if l.len() - l.trim_start().len() >= 4 {
                    body.push(l.chars().skip(4).collect());
                    i += 1;
                } else {
                    break;
                }
            }
            while body.last().is_some_and(String::is_empty) {
                body.pop();
            }
            out.push(MdBlock::Code {
                lines: body,
                lang: String::new(),
            });
            continue;
        }

        if let Some((label, head)) = extensions::footnote(line) {
            let key = normalize_ref(label);
            let mut text = format!("**^{label}**  {head}");
            i += 1;
            while i < lines.len() && lines[i].starts_with("    ") {
                text.push(' ');
                text.push_str(lines[i].trim_start());
                i += 1;
            }
            out.push(MdBlock::Footnote {
                key,
                body: inline(&text, links, focused, theme, defs),
            });
            continue;
        }

        if is_thematic_break(trimmed) {
            out.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        if let Some(level) = atx_heading_level(trimmed) {
            let text = atx_heading_text(trimmed, level);
            out.push(MdBlock::Heading {
                level,
                spans: inline(text, links, focused, theme, defs),
            });
            i += 1;
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quoted = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim_start();
                if t.starts_with('>') {
                    quoted.push(strip_quote_marker(t));
                    i += 1;
                } else if t.is_empty() {
                    break;
                } else {
                    // Lazy continuation: a non-blank, non-`>` line still
                    // belongs to the quote paragraph (CommonMark laziness).
                    quoted.push(lines[i].to_owned());
                    i += 1;
                }
            }
            let note = quoted.first().and_then(|s| Callout::parse(s));
            let inner = &quoted[usize::from(note.is_some())..];
            out.push(MdBlock::Quote(
                note,
                blocks_into(&inner.join("\n"), links, focused, theme, defs),
            ));
            continue;
        }

        if starts_table(&lines, i) {
            let aligns = table_delim_aligns(lines[i + 1]).expect("starts_table verified it");
            let ncols = aligns.len();
            let mut header = Vec::with_capacity(ncols);
            for c in normalize_row(split_table_row(line), ncols) {
                header.push(inline(&c, links, focused, theme, defs));
            }
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row = lines[i];
                let t = row.trim();
                if t.is_empty() || !t.contains('|') || table_delim_aligns(row).is_some() {
                    break;
                }
                let mut cells = Vec::with_capacity(ncols);
                for c in normalize_row(split_table_row(row), ncols) {
                    cells.push(inline(&c, links, focused, theme, defs));
                }
                rows.push(cells);
                i += 1;
            }
            out.push(MdBlock::Table {
                aligns,
                header,
                rows,
            });
            continue;
        }

        if let Some(marker) = list_marker(line) {
            let (block, next) = parse_list(&lines, i, marker, links, focused, theme, defs);
            out.push(block);
            i = next;
            continue;
        }

        // Paragraph: gather following lines until a blank line or a line that
        // begins a different construct. Soft breaks join with a space. A
        // `===`/`---`-only line right after paragraph text is a setext
        // heading underline (it takes priority over a thematic break in that
        // position, per CommonMark) and turns the paragraph into a heading.
        let mut buf = String::new();
        let mut setext = None;
        while i < lines.len() {
            let l = lines[i];
            let t = l.trim_start();
            if !buf.is_empty() {
                if let Some(level) = setext_level(t) {
                    setext = Some(level);
                    i += 1; // consume the underline
                    break;
                }
            }
            if t.is_empty()
                || is_thematic_break(t)
                || extensions::footnote(l).is_some()
                || atx_heading_level(t).is_some()
                || fence_open(t).is_some()
                || t.starts_with('>')
                || list_marker(l).is_some()
                || starts_table(&lines, i)
            {
                break;
            }
            if !buf.is_empty() {
                buf.push(' ');
            }
            buf.push_str(t);
            i += 1;
        }
        let spans = inline(&buf, links, focused, theme, defs);
        out.push(match setext {
            Some(level) => MdBlock::Heading { level, spans },
            None => MdBlock::Paragraph(spans),
        });
    }
    out
}

/// The kind and indent of a list item's marker line.
#[derive(Debug, Clone, Copy)]
struct ListMarker {
    /// Columns of leading whitespace before the marker.
    indent: usize,
    /// `Some(n)` for an ordered item starting at `n`; `None` for a bullet.
    ordered: Option<u64>,
    /// Column count of marker + the single required space after it.
    width: usize,
}

/// Recognises a list item at the start of `line`, returning its marker shape.
fn list_marker(line: &str) -> Option<ListMarker> {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if matches!(first, '-' | '*' | '+') {
        // `* * *` is a thematic break, not a one-item list.
        if is_thematic_break(rest) {
            return None;
        }
        let after = &rest[first.len_utf8()..];
        if after.starts_with(' ') || after.is_empty() {
            return Some(ListMarker {
                indent,
                ordered: None,
                width: 2,
            });
        }
        return None;
    }
    // Ordered: one or more digits then `.` or `)` then a space.
    let count = rest.bytes().take(10).take_while(u8::is_ascii_digit).count();
    let digits = &rest[..count];
    if digits.is_empty() || digits.len() > 9 {
        return None;
    }
    let delim = rest[digits.len()..].chars().next()?;
    if delim != '.' && delim != ')' {
        return None;
    }
    let after = &rest[digits.len() + 1..];
    if after.starts_with(' ') || after.is_empty() {
        Some(ListMarker {
            indent,
            ordered: Some(digits.parse().unwrap_or(1)),
            width: digits.len() + 2,
        })
    } else {
        None
    }
}

/// Parses one whole list starting at `lines[start]`. Returns the block and the
/// index of the first line after it. Items collect their own marker line plus
/// any following lines indented past the marker (nested lists, lazy
/// continuation), which are recursively parsed as block content.
fn parse_list(
    lines: &[&str],
    start: usize,
    first: ListMarker,
    links: &mut Vec<Link<'static>>,
    focused: Option<usize>,
    theme: &MarkdownTheme,
    defs: &LinkDefs,
) -> (MdBlock, usize) {
    let ordered = first.ordered.is_some();
    let list_start = first.ordered.unwrap_or(1);
    let mut items: Vec<MdItem> = Vec::new();
    let mut loose = false;
    let mut i = start;
    while i < lines.len() {
        let Some(m) = list_marker(lines[i]) else {
            break;
        };
        if m.indent != first.indent || m.ordered.is_some() != ordered {
            break;
        }
        // The item body: text after the marker, then continuation lines that
        // are blank or indented at least to the content column.
        let content_col = m.indent + m.width;
        let mut body = Vec::new();
        let head = &lines[i][lines[i].len().min(content_col)..];
        let marker = extensions::task(head);
        let task = marker.map(|(checked, _)| TaskMarker {
            checked,
            line: i,
            column: content_col + 1,
            byte: None,
        });
        body.push(marker.map_or(head, |(_, label)| label).to_owned());
        i += 1;
        let mut saw_blank = false;
        let mut interior_blank = false;
        let mut end_list = false;
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                saw_blank = true;
                body.push(String::new());
                i += 1;
                continue;
            }
            let lead = l.len() - l.trim_start().len();
            if lead >= content_col {
                // Content resuming after a blank means the item has
                // blank-separated blocks — that makes the whole list loose.
                if saw_blank {
                    interior_blank = true;
                }
                body.push(l[content_col.min(l.len())..].to_owned());
                i += 1;
            } else if list_marker(l).is_some() {
                break;
            } else if saw_blank {
                // A non-indented line after a blank starts a new block: it
                // ends this item *and* the list (no lazy continuation across
                // a paragraph break — that is what made `---` get swallowed).
                end_list = true;
                break;
            } else {
                // Lazy paragraph continuation of the current item.
                body.push(l.trim_start().to_owned());
                i += 1;
            }
        }
        while body.last().is_some_and(|s| s.is_empty()) {
            body.pop();
        }
        let item_blocks = blocks_into(&body.join("\n"), links, focused, theme, defs);
        // CommonMark looseness: a blank line *between* this item's blocks
        // (`interior_blank`), or *between* this item and a following sibling
        // marker, makes the whole list loose. A blank that merely ends the
        // list, or a trailing blank before EOF, stays tight — and a nested
        // sub-list with no blank line before it is still tight.
        let next_is_sibling = i < lines.len()
            && list_marker(lines[i])
                .is_some_and(|m| m.indent == first.indent && m.ordered.is_some() == ordered);
        if interior_blank || (saw_blank && !end_list && next_is_sibling) {
            loose = true;
        }
        items.push(MdItem {
            blocks: item_blocks,
            task,
        });
        if end_list {
            break;
        }
    }
    (
        MdBlock::List {
            ordered,
            start: list_start,
            items,
            loose,
        },
        i,
    )
}

/// `Some(((fence_char, length), info))` if `trimmed` opens a fenced code block.
fn fence_open(trimmed: &str) -> Option<((char, usize), &str)> {
    for fence in ['`', '~'] {
        let run = trimmed.chars().take_while(|&c| c == fence).count();
        if run >= 3 {
            let info = trimmed[run..].trim();
            // An info string may not itself contain a backtick fence char.
            if fence == '`' && info.contains('`') {
                continue;
            }
            return Some(((fence, run), info));
        }
    }
    None
}

/// A closing fence must be at least as long as the opener.
fn fence_close(trimmed: &str, (fence, minimum): (char, usize)) -> bool {
    let run = trimmed.chars().take_while(|&c| c == fence).count();
    run >= minimum && trimmed[run..].trim().is_empty()
}

/// ATX heading level (count of leading `#`, 1..=6) if `trimmed` is one.
fn atx_heading_level(trimmed: &str) -> Option<u8> {
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes) {
        let after = &trimmed[hashes..];
        if after.is_empty() || after.starts_with(' ') {
            return Some(hashes as u8);
        }
    }
    None
}

/// The inline text of an ATX heading, with the leading `#`s and any optional
/// closing run of `#`s removed.
fn atx_heading_text(trimmed: &str, level: u8) -> &str {
    let body = trimmed[level as usize..].trim();
    body.trim_end_matches('#').trim_end()
}

/// Whether `trimmed` is a thematic break: ≥3 of one of `-`/`*`/`_`, only those
/// chars and spaces.
fn is_thematic_break(trimmed: &str) -> bool {
    for marker in ['-', '*', '_'] {
        let count = trimmed.chars().filter(|&c| c == marker).count();
        if count >= 3 && trimmed.chars().all(|c| c == marker || c == ' ') {
            return true;
        }
    }
    false
}

/// A setext heading underline: a run of only `=` (level 1) or only `-`
/// (level 2), trailing spaces allowed, at least one marker char.
fn setext_level(t: &str) -> Option<u8> {
    let s = t.trim_end();
    if s.is_empty() {
        return None;
    }
    if s.chars().all(|c| c == '=') {
        Some(1)
    } else if s.chars().all(|c| c == '-') {
        Some(2)
    } else {
        None
    }
}

/// Drops a `>` quote marker and the single optional space after it.
fn strip_quote_marker(trimmed: &str) -> String {
    let rest = &trimmed[1..];
    rest.strip_prefix(' ').unwrap_or(rest).to_owned()
}

/// A GFM pipe table starts at `lines[i]` iff that line has a `|` and the next
/// line is a valid alignment delimiter row. Requiring the delimiter row is
/// what keeps an ordinary `a | b` paragraph from being misread as a table.
fn starts_table(lines: &[&str], i: usize) -> bool {
    i + 1 < lines.len()
        && lines[i].contains('|')
        && !lines[i].trim().is_empty()
        && table_delim_aligns(lines[i + 1]).is_some()
}

/// Parses a table delimiter row into per-column [`Alignment`]s, or `None` if
/// it is not one. Each cell must be `-`s with an optional leading/trailing `:`
/// (`:--`=left, `:-:`=center, `--:`=right, `---`=left default).
fn table_delim_aligns(line: &str) -> Option<Vec<Alignment>> {
    if !line.contains('|') && !line.contains('-') {
        return None;
    }
    let cells = split_table_row(line);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for cell in &cells {
        let c = cell.trim();
        if c.is_empty() || !c.contains('-') || !c.chars().all(|ch| ch == '-' || ch == ':') {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        // A `:` may only sit at the ends: the middle is all dashes.
        if c[usize::from(left)..c.len() - usize::from(right)]
            .chars()
            .any(|ch| ch != '-')
        {
            return None;
        }
        aligns.push(match (left, right) {
            (true, true) => Alignment::Center,
            (false, true) => Alignment::Right,
            _ => Alignment::Left,
        });
    }
    Some(aligns)
}

/// Splits one table row into trimmed cell strings: a single optional leading
/// and trailing `|` is dropped, the row is split on unescaped `|`, and `\|`
/// is unescaped to a literal pipe.
fn split_table_row(line: &str) -> Vec<String> {
    let mut s = line.trim();
    s = s.strip_prefix('|').unwrap_or(s);
    if s.ends_with('|') && !s.ends_with("\\|") {
        s = &s[..s.len() - 1];
    }
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            cur.push('|');
            chars.next();
        } else if c == '|' {
            cells.push(cur.trim().to_owned());
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_owned());
    cells
}

/// Pads a row with empty cells (or truncates extras) so it has exactly `ncols`
/// cells — GFM's rule for ragged rows.
fn normalize_row(mut cells: Vec<String>, ncols: usize) -> Vec<String> {
    cells.resize(ncols, String::new());
    cells
}

// ---------------------------------------------------------------------------
// Inline parser
// ---------------------------------------------------------------------------

/// One lexed inline unit.
///
/// Lexing once, *before* emphasis resolution, is what makes a
/// backslash-escaped `*` provably inert: it becomes a [`Lit`](InlineTok::Lit),
/// never a [`Delim`](InlineTok::Delim), so no later pass can revive it as an
/// emphasis marker (the bug a re-scanning two-pass parser invites).
#[derive(Debug, Clone, PartialEq, Eq)]
enum InlineTok {
    /// A literal char: an ordinary char, or the unescaped target of `\X`.
    Lit(char),
    /// An active emphasis or strike delimiter outside code.
    Delim(char),
    /// A resolved code span's literal content; never re-parsed.
    Code(String),
    /// A resolved `[label](href)` or `<autolink>`. `label` is raw markdown
    /// (re-parsed for display so emphasis inside link text works); `href` is
    /// the literal target, kept out of the rendered glyphs. `focused` is set
    /// only on the one link at [`Markdown::focused_link`].
    Link {
        label: String,
        href: String,
        focused: bool,
        index: Option<usize>,
    },
    /// A resolved `![alt](src)` image. Terminals can't show the bitmap, so the
    /// `alt` text is rendered (styled) in its place; `src` is intentionally
    /// not surfaced yet (no activation semantics, unlike a link).
    Image { alt: String },
}

/// Parses inline markdown into owned styled spans.
///
/// Precedence follows CommonMark's shape closely enough for real docs: a
/// backslash escapes the next ASCII punctuation char; `` `code` `` binds
/// tighter than emphasis and is never re-parsed; `**`/`__` is strong, `*`/`_`
/// is emphasis, `***`/`___` is both, matched non-greedily and recursively so
/// `**a *b* c**` nests. `_` does not open or close inside a word so
/// `snake_case` is left alone.
/// Plain-text + default-theme inline parse: used to derive a link's registry
/// label (markup stripped) and by the inline unit tests.
fn parse_inline(text: &str) -> Vec<Span<'static>> {
    inline_spans_and_links(text, 0, None, &MarkdownTheme::default(), &LinkDefs::new())
        .0
        .spans
}

/// Like [`parse_inline`] but also returns the links it contains, in order,
/// and flags the one whose *document* index (`base` + its local position)
/// equals `focused` so it renders with the focus style. The registry label
/// is the link's *rendered plain text* (markup stripped), which is what a
/// host shows in a "links in this document" affordance.
fn inline_spans_and_links(
    text: &str,
    base: usize,
    focused: Option<usize>,
    theme: &MarkdownTheme,
    defs: &LinkDefs,
) -> (Inline, Vec<Link<'static>>) {
    let resolved = resolve_refs(text, defs);
    let prepared = prepare_html(&resolved);
    let mut toks = lex_inline(&prepared);
    let mut links = Vec::new();
    for t in &mut toks {
        if let InlineTok::Link {
            label,
            href,
            focused: is_focused,
            index,
        } = t
        {
            *index = Some(base + links.len());
            let plain: String = parse_inline(label)
                .iter()
                .map(|s| s.content.as_ref())
                .collect();
            if focused == Some(base + links.len()) {
                *is_focused = true;
            }
            links.push(Link::new(plain, href.clone()));
        }
    }
    let mut out = Inline::default();
    render_toks(&toks, Style::new(), theme, &mut out);
    (out, links)
}

/// Document-scoped link reference definitions: a normalised label → its
/// destination. Resolved before inline parsing so `[text][label]` and friends
/// become ordinary inline links the existing lexer already handles.
type LinkDefs = std::collections::BTreeMap<String, String>;

/// CommonMark label matching is case-insensitive and whitespace-collapsed.
fn normalize_ref(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Parses a link reference definition line — `[label]: dest "optional title"`
/// with ≤3 leading spaces — into `(label, dest)`, or `None`.
fn parse_def_line(line: &str) -> Option<(String, String)> {
    let indent = line.len() - line.trim_start().len();
    if indent > 3 {
        return None;
    }
    let s = line.trim_start();
    if !s.starts_with('[') {
        return None;
    }
    let chars: Vec<char> = s.chars().collect();
    let mut j = 1;
    while j < chars.len() && chars[j] != ']' {
        if chars[j] == '\\' && j + 1 < chars.len() {
            j += 1;
        }
        j += 1;
    }
    if j >= chars.len() || chars.get(j + 1) != Some(&':') {
        return None;
    }
    let label: String = chars[1..j].iter().collect();
    if label.trim().is_empty() {
        return None;
    }
    let rest: String = chars[j + 2..].iter().collect();
    let rest = rest.trim();
    let dest = rest.split_whitespace().next()?;
    let dest = dest
        .strip_prefix('<')
        .and_then(|d| d.strip_suffix('>'))
        .unwrap_or(dest);
    if dest.is_empty() {
        return None;
    }
    Some((label, dest.to_owned()))
}

/// Scans link reference definitions out of `src`, returning the def map and
/// the source with definition lines blanked so they never render.
fn collect_defs(src: &str) -> (LinkDefs, Cow<'_, str>) {
    let skip = extensions::frontmatter(src).map_or(0, |f| f.lines);
    if skip == 0 && !src.contains('[') && !src.contains('\r') {
        return (LinkDefs::new(), Cow::Borrowed(src));
    }
    let mut defs = LinkDefs::new();
    let mut kept: Vec<&str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (line_no, raw) in src.split('\n').enumerate() {
        if line_no < skip {
            kept.push("");
            continue;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim_start();
        // Definitions inside a fenced code block are code, not definitions.
        match fence {
            Some(f) if fence_close(trimmed, f) => fence = None,
            Some(_) => {}
            None => {
                if let Some((f, _)) = fence_open(trimmed) {
                    fence = Some(f);
                } else if let Some((label, _)) = extensions::footnote(line) {
                    let id = normalize_ref(label);
                    defs.entry(format!("^{id}"))
                        .or_insert_with(|| format!("#fn:{id}"));
                } else if let Some((label, dest)) = parse_def_line(line) {
                    defs.entry(normalize_ref(&label)).or_insert(dest);
                    kept.push("");
                    continue;
                }
            }
        }
        kept.push(line);
    }
    (defs, Cow::Owned(kept.join("\n")))
}

/// Rewrites reference links/images — full `[t][label]`, collapsed `[t][]`,
/// shortcut `[t]`, and their `![...]` image forms — into ordinary inline
/// `[t](dest)` when the label resolves in `defs`. Unresolved references and
/// inline `[t](url)` links are copied through untouched (CommonMark: an
/// unknown reference renders literally); code spans pass verbatim.
fn resolve_refs<'a>(text: &'a str, defs: &LinkDefs) -> Cow<'a, str> {
    if defs.is_empty() || !text.contains('[') {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '`' {
            let fence = chars[i..].iter().take_while(|&&x| x == '`').count();
            if let Some(close) = find_backtick_run(&chars, i + fence, fence) {
                out.extend(chars[i..close + fence].iter());
                i = close + fence;
                continue;
            }
        }
        if c == '\\' && i + 1 < n {
            out.push(c);
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        let bang = c == '!' && chars.get(i + 1) == Some(&'[');
        if c == '[' || bang {
            let open = if bang { i + 1 } else { i };
            if let Some((text_inner, label, next)) = scan_reference(&chars, open) {
                let key = normalize_ref(if label.is_empty() {
                    &text_inner
                } else {
                    &label
                });
                if let Some(dest) = defs.get(&key) {
                    if bang {
                        out.push('!');
                    }
                    out.push('[');
                    out.push_str(&text_inner);
                    out.push_str("](");
                    out.push_str(dest);
                    out.push(')');
                    i = next;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    Cow::Owned(out)
}

/// Scans a `[text]` then optional `[label]` starting at `chars[open] == '['`.
/// Returns `(text, label, next)` where an absent/empty `[label]` yields an
/// empty `label` (shortcut/collapsed). `None` if `[text]` is unbalanced or is
/// immediately an inline link (`](`), which the lexer handles instead.
fn scan_reference(chars: &[char], open: usize) -> Option<(String, String, usize)> {
    let n = chars.len();
    let mut j = open + 1;
    let mut depth = 1;
    while j < n {
        match chars[j] {
            '\\' if j + 1 < n => j += 2,
            '[' => {
                depth += 1;
                j += 1;
            }
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    if depth != 0 {
        return None;
    }
    let text: String = chars[open + 1..j].iter().collect();
    // `](` is an inline link — leave it for the lexer.
    if chars.get(j + 1) == Some(&'(') {
        return None;
    }
    if chars.get(j + 1) == Some(&'[') {
        let mut k = j + 2;
        let mut d = 1;
        while k < n {
            match chars[k] {
                '\\' if k + 1 < n => k += 2,
                '[' => {
                    d += 1;
                    k += 1;
                }
                ']' => {
                    d -= 1;
                    if d == 0 {
                        break;
                    }
                    k += 1;
                }
                _ => k += 1,
            }
        }
        if d != 0 {
            return None;
        }
        let label: String = chars[j + 2..k].iter().collect();
        Some((text, label, k + 1))
    } else {
        Some((text, String::new(), j + 1))
    }
}

/// Terminal HTML "passthrough" at the inline layer, applied before lexing:
///
/// - named and numeric (`&#dd;` / `&#xhh;`) entities are decoded to their
///   characters;
/// - `<!-- … -->` comments are removed;
/// - `<b>`/`<strong>` → `**`, `<i>`/`<em>` → `*`, `<code>` → `` ` ``,
///   `<br>`/`<br/>` → a hard line break, so the existing emphasis/code engine
///   renders them;
/// - every other tag is stripped (its text content is kept);
/// - inline code spans pass through verbatim (HTML is never interpreted
///   inside code), backslash escapes are preserved, and `<…>` autolinks are
///   left for the lexer.
fn prepare_html(text: &str) -> Cow<'_, str> {
    if !text.contains(['<', '&']) {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '`' {
            let fence = chars[i..].iter().take_while(|&&x| x == '`').count();
            if let Some(close) = find_backtick_run(&chars, i + fence, fence) {
                out.extend(chars[i..close + fence].iter());
                i = close + fence;
                continue;
            }
        }
        if c == '\\' && i + 1 < n {
            out.push(c);
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '&' {
            if let Some((decoded, len)) = decode_entity(&chars, i) {
                out.push_str(&decoded);
                i += len;
                continue;
            }
        }
        if c == '<' {
            if scan_autolink(&chars, i).is_some() {
                out.push(c);
                i += 1;
                continue;
            }
            if chars[i..].starts_with(&['<', '!', '-', '-']) {
                let mut j = i + 4;
                while j + 2 < n && !(chars[j] == '-' && chars[j + 1] == '-' && chars[j + 2] == '>')
                {
                    j += 1;
                }
                i = if j + 2 < n { j + 3 } else { n };
                continue;
            }
            if let Some((repl, len)) = map_html_tag(&chars, i) {
                out.push_str(repl);
                i += len;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    Cow::Owned(out)
}

/// Decodes an HTML entity beginning at `chars[i] == '&'`. Returns the decoded
/// text and the number of `char`s consumed (including `&` and `;`), or `None`
/// if it is not a well-formed entity (then `&` is a literal).
fn decode_entity(chars: &[char], i: usize) -> Option<(String, usize)> {
    let n = chars.len();
    let semi = (i + 1..n.min(i + 33)).find(|&k| chars[k] == ';')?;
    let body: String = chars[i + 1..semi].iter().collect();
    let len = semi - i + 1;
    if let Some(num) = body.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        let ch = char::from_u32(code)?;
        return Some((ch.to_string(), len));
    }
    let decoded = match body.as_str() {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00a0}",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "laquo" => "«",
        "raquo" => "»",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "deg" => "°",
        "plusmn" => "±",
        "times" => "×",
        "divide" => "÷",
        "micro" => "µ",
        "para" => "¶",
        "sect" => "§",
        "middot" => "·",
        "bull" => "•",
        "dagger" => "†",
        "Dagger" => "‡",
        "frac12" => "½",
        "frac14" => "¼",
        "frac34" => "¾",
        "sup2" => "²",
        "sup3" => "³",
        "larr" => "←",
        "rarr" => "→",
        "uarr" => "↑",
        "darr" => "↓",
        "harr" => "↔",
        "infin" => "∞",
        "ne" => "≠",
        "le" => "≤",
        "ge" => "≥",
        "equiv" => "≡",
        "asymp" => "≈",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "check" => "✓",
        "cross" => "✗",
        "star" => "★",
        "hearts" => "♥",
        _ => return None,
    };
    Some((decoded.to_owned(), len))
}

/// Maps an HTML tag beginning at `chars[i] == '<'` to its markdown
/// replacement (`""` strips an unrecognised but well-formed tag, keeping its
/// inner text). Returns the replacement and `char`s consumed, or `None` if
/// this is not a well-formed tag (then `<` is a literal).
fn map_html_tag(chars: &[char], i: usize) -> Option<(&'static str, usize)> {
    let n = chars.len();
    let mut j = i + 1;
    if j < n && chars[j] == '/' {
        j += 1;
    }
    let name_start = j;
    while j < n && chars[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == name_start {
        return None; // `<` not followed by a tag name
    }
    let name: String = chars[name_start..j].iter().collect();
    // Skip to the closing `>` (attributes/`/` are ignored).
    let close = (j..n).find(|&k| chars[k] == '>')?;
    let len = close - i + 1;
    let repl = match name.to_ascii_lowercase().as_str() {
        "b" | "strong" => "**",
        "i" | "em" => "*",
        "code" => "`",
        "br" => "\n",
        _ => "",
    };
    Some((repl, len))
}

/// Lexes `text` into [`InlineTok`]s: backslash escapes and code spans are
/// resolved here (highest precedence), so what remains for emphasis resolution
/// is an unambiguous stream of literals and active delimiters.
fn lex_inline(text: &str) -> Vec<InlineTok> {
    let chars: Vec<char> = text.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            toks.push(InlineTok::Lit(chars[i + 1]));
            i += 2;
            continue;
        }
        if c == '`' {
            let fence = chars[i..].iter().take_while(|&&c| c == '`').count();
            if let Some(close) = find_backtick_run(&chars, i + fence, fence) {
                let raw: String = chars[i + fence..close].iter().collect();
                toks.push(InlineTok::Code(trim_code_span(&raw)));
                i = close + fence;
                continue;
            }
            // An unmatched backtick run is literal text.
            toks.extend(std::iter::repeat_n(InlineTok::Lit('`'), fence));
            i += fence;
            continue;
        }
        if c == '!' && chars.get(i + 1) == Some(&'[') {
            // An image is link syntax with a `!` sigil: `![alt](src)`.
            if let Some((alt, _src, next)) = scan_link(&chars, i + 1) {
                toks.push(InlineTok::Image { alt });
                i = next;
                continue;
            }
        }
        if c == '[' {
            if let Some((label, href, next)) = scan_link(&chars, i) {
                toks.push(InlineTok::Link {
                    label,
                    href,
                    focused: false,
                    index: None,
                });
                i = next;
                continue;
            }
        }
        if c == '<' {
            if let Some((target, next)) = scan_autolink(&chars, i) {
                let href = if is_email(&target) {
                    format!("mailto:{target}")
                } else {
                    target.clone()
                };
                toks.push(InlineTok::Link {
                    label: target,
                    href,
                    focused: false,
                    index: None,
                });
                i = next;
                continue;
            }
        }
        toks.push(if matches!(c, '*' | '_' | '~') {
            InlineTok::Delim(c)
        } else {
            InlineTok::Lit(c)
        });
        i += 1;
    }
    toks
}

/// Index of the start of the next run of exactly `len` backticks at or after
/// `from`, or `None`. A longer run does not close a shorter fence.
fn find_backtick_run(chars: &[char], from: usize, len: usize) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if chars[i] == '`' {
            let run = chars[i..].iter().take_while(|&&c| c == '`').count();
            if run == len {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// Scans `[label](href)` starting at `chars[i] == '['`. Returns the raw label,
/// the cleaned href, and the index just past the `)`, or `None` if the shape
/// is incomplete (then `[` is treated as a literal). Brackets and parens are
/// balanced; `\]`/`\)` are escaped; an optional `"title"` and `<…>` wrapper on
/// the destination are dropped. Link labels do not contain another link.
fn scan_link(chars: &[char], i: usize) -> Option<(String, String, usize)> {
    let n = chars.len();
    let mut j = i + 1;
    let mut depth = 1;
    while j < n {
        match chars[j] {
            '\\' if j + 1 < n => j += 2,
            '[' => {
                depth += 1;
                j += 1;
            }
            ']' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    if depth != 0 || j + 1 >= n || chars[j + 1] != '(' {
        return None;
    }
    let label: String = chars[i + 1..j].iter().collect();
    let mut k = j + 2;
    let mut pdepth = 1;
    while k < n {
        match chars[k] {
            '\\' if k + 1 < n => k += 2,
            '(' => {
                pdepth += 1;
                k += 1;
            }
            ')' => {
                pdepth -= 1;
                if pdepth == 0 {
                    break;
                }
                k += 1;
            }
            _ => k += 1,
        }
    }
    if pdepth != 0 {
        return None;
    }
    let dest: String = chars[j + 2..k].iter().collect();
    let dest = dest.trim();
    // Drop an optional `"title"`: the href is the first whitespace-free run.
    let href = dest.split_whitespace().next().unwrap_or("");
    let href = href
        .strip_prefix('<')
        .and_then(|h| h.strip_suffix('>'))
        .unwrap_or(href);
    Some((label, href.to_owned(), k + 1))
}

/// Scans an `<scheme:…>` / `<email>` autolink at `chars[i] == '<'`. Returns
/// the inner target and the index past `>`, or `None` if it is not a valid
/// autolink (no spaces/controls; an absolute scheme or an email shape).
fn scan_autolink(chars: &[char], i: usize) -> Option<(String, usize)> {
    let n = chars.len();
    let mut j = i + 1;
    while j < n && chars[j] != '>' {
        if chars[j].is_whitespace() || chars[j] == '<' {
            return None;
        }
        j += 1;
    }
    if j >= n {
        return None;
    }
    let inner: String = chars[i + 1..j].iter().collect();
    let scheme_uri = inner.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-')
    });
    if scheme_uri || is_email(&inner) {
        Some((inner, j + 1))
    } else {
        None
    }
}

/// A minimal `local@domain.tld` shape check for autolink emails.
fn is_email(s: &str) -> bool {
    match s.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    }
}

/// One leading and one trailing space are stripped from a code span iff it is
/// space-padded on both sides and not all spaces (CommonMark rule).
fn trim_code_span(s: &str) -> String {
    if s.len() >= 2 && s.starts_with(' ') && s.ends_with(' ') && s.chars().any(|c| c != ' ') {
        s[1..s.len() - 1].to_owned()
    } else {
        s.to_owned()
    }
}

fn emphasis_style(theme: &MarkdownTheme, base: Style, need: usize, delimiter: char) -> Style {
    match need {
        _ if delimiter == '~' => base.add_modifier(Modifier::CROSSED_OUT),
        n if n >= 3 => base.patch(theme.strong).patch(theme.emphasis),
        2 => base.patch(theme.strong),
        _ => base.patch(theme.emphasis),
    }
}

/// Recursively resolves emphasis over a token slice, appending styled spans.
///
/// Finds the first balanced delimiter pair, emits the literal text before it,
/// recurses into the emphasised inner slice with the patched style, then
/// advances over the remainder without growing the stack for sibling spans.
fn render_toks(mut toks: &[InlineTok], base: Style, theme: &MarkdownTheme, out: &mut Inline) {
    while let Some((open, need, close, delimiter)) = find_emph_tok(toks) {
        emit_literal(&toks[..open], base, theme, out);
        let style = emphasis_style(theme, base, need, delimiter);
        render_toks(&toks[open + need..close], style, theme, out);
        toks = &toks[close + need..];
    }
    emit_literal(toks, base, theme, out);
}

/// Emits a delimiter-free token slice as styled spans: literals (and inert
/// stray delimiters) become text under `base`; a code token is its own span.
fn emit_literal(toks: &[InlineTok], base: Style, theme: &MarkdownTheme, out: &mut Inline) {
    let mut buf = String::new();
    for t in toks {
        match t {
            InlineTok::Lit(c) | InlineTok::Delim(c) => buf.push(*c),
            InlineTok::Code(s) => {
                if !buf.is_empty() {
                    out.push(Span::styled(std::mem::take(&mut buf), base));
                }
                out.push(Span::styled(s.clone(), base.patch(theme.code)));
            }
            InlineTok::Link {
                label,
                focused,
                index,
                ..
            } => {
                if !buf.is_empty() {
                    out.push(Span::styled(std::mem::take(&mut buf), base));
                }
                // The label is re-parsed so emphasis/code inside link text
                // works; the link style sits beneath it (the focused link
                // gets the selection patch on top). The href never reaches
                // the glyphs — `Markdown::links()` exposes it instead.
                let link_style = if *focused {
                    base.patch(theme.link).patch(theme.link_focused)
                } else {
                    base.patch(theme.link)
                };
                let inner = lex_inline(label);
                let start = out.len;
                render_toks(&inner, link_style, theme, out);
                if let Some(index) = index {
                    out.links.push(InlineLink {
                        index: *index,
                        cells: start..out.len,
                    });
                }
            }
            InlineTok::Image { alt } => {
                if !buf.is_empty() {
                    out.push(Span::styled(std::mem::take(&mut buf), base));
                }
                // The bitmap can't render in a terminal; the alt text stands
                // in for it, distinctly styled (and itself inline-parsed so
                // emphasis inside alt text still works).
                let inner = lex_inline(alt);
                render_toks(&inner, base.patch(theme.image), theme, out);
            }
        }
    }
    if !buf.is_empty() {
        out.push(Span::styled(buf, base));
    }
}

// Both borrowed text and full documents use the same delimiter rules.
trait EmphasisToken {
    fn literal(&self) -> Option<char>;
    fn delimiter(&self) -> Option<char>;
}

impl EmphasisToken for InlineTok {
    fn literal(&self) -> Option<char> {
        if let Self::Lit(c) = self {
            Some(*c)
        } else {
            None
        }
    }
    fn delimiter(&self) -> Option<char> {
        if let Self::Delim(c) = self {
            Some(*c)
        } else {
            None
        }
    }
}

/// Whether the token at `idx` is a `Lit` whose char satisfies `f` (a `Delim`
/// or `Code` neighbour counts as neither whitespace nor alphanumeric).
fn lit_is(toks: &[impl EmphasisToken], idx: usize, f: impl Fn(char) -> bool) -> bool {
    toks.get(idx)
        .and_then(EmphasisToken::literal)
        .is_some_and(f)
}

/// Finds the first balanced emphasis: `(open, need, close, char)` where `need`
/// is 1 (em), 2 (strong) or 3 (both). A run opens only before a non-space and
/// closes only after a non-space; `_` may not be intra-word.
fn find_emph_tok(toks: &[impl EmphasisToken]) -> Option<(usize, usize, usize, char)> {
    let n = toks.len();
    let mut i = 0;
    while i < n {
        if let Some(c) = toks[i].delimiter() {
            let run = toks[i..]
                .iter()
                .take_while(|t| t.delimiter() == Some(c))
                .count();
            if c == '~' && run != 2 {
                i += run;
                continue;
            }
            let need = run.min(3);
            // Opener: char after the run is not whitespace; for `_`, the char
            // before the run is not alphanumeric (no intra-word emphasis).
            let opens = !lit_is(toks, i + run, char::is_whitespace)
                && toks.get(i + run).is_some()
                && (c != '_' || i == 0 || !lit_is(toks, i - 1, char::is_alphanumeric));
            if opens {
                if let Some(close) = find_close_tok(toks, i + run, c, need) {
                    return Some((i, need, close, c));
                }
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// The index of a closing `c`-run of at least `need` at or after `from`, valid
/// only when preceded by a non-space (and, for `_`, not followed by an
/// alphanumeric so it stays out of words).
fn find_close_tok(toks: &[impl EmphasisToken], from: usize, c: char, need: usize) -> Option<usize> {
    let n = toks.len();
    let mut i = from;
    while i < n {
        if toks[i].delimiter() == Some(c) {
            let here = toks[i..]
                .iter()
                .take_while(|t| t.delimiter() == Some(c))
                .count();
            if here >= need
                && (c != '~' || here == 2)
                && i > from
                && !lit_is(toks, i - 1, char::is_whitespace)
                && (c != '_' || !lit_is(toks, i + here, char::is_alphanumeric))
            {
                return Some(i);
            }
            i += here;
        } else {
            i += 1;
        }
    }
    None
}

// Track source cell ranges separately from styling. Adjacent links can
// share the same style, and wrapping can discard a space inside a label.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InlineLink {
    index: usize,
    cells: std::ops::Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Inline {
    spans: Vec<Span<'static>>,
    links: Vec<InlineLink>,
    len: usize,
}

impl Inline {
    fn push(&mut self, s: Span<'static>) {
        if s.content.is_empty() {
            return;
        }
        self.len += s.content.chars().count();
        match self.spans.last_mut() {
            Some(last) if last.style == s.style => last.content.to_mut().push_str(&s.content),
            _ => self.spans.push(s),
        }
    }
    #[cfg(test)]
    fn plain(text: &'static str) -> Self {
        let mut inline = Self::default();
        inline.push(Span::raw(text));
        inline
    }
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

struct LayoutContext<'a> {
    theme: &'a MarkdownTheme,
    diagrams: bool,
    cache: Option<&'a DiagramCache>,
    navigation: Option<&'a mut Navigation>,
}

impl LayoutContext<'_> {
    fn index_block(&mut self, origin: (usize, usize), index: usize, rows: std::ops::Range<usize>) {
        if origin == (0, 0) {
            if let Some(navigation) = self.navigation.as_deref_mut() {
                navigation.blocks[index].rows = rows;
            }
        }
    }
}

/// Appends the display rows for `blocks` (a content area `width` wide) to
/// `out`. When `spacing` is set, a blank spacer row separates adjacent blocks
/// so the document breathes the way a rendered page does. A *tight* list
/// passes `spacing` off so a nested list sits directly under its parent; a
/// *loose* list (parsed per CommonMark) passes it on and additionally emits a
/// spacer row between items.
fn layout_blocks(
    blocks: &[MdBlock],
    width: usize,
    spacing: bool,
    context: &mut LayoutContext<'_>,
    origin: (usize, usize),
    out: &mut Vec<Line<'static>>,
) {
    let theme = context.theme;
    let diagrams = context.diagrams;
    let cache = context.cache;
    let (x, y) = origin;
    for (idx, block) in blocks.iter().enumerate() {
        if spacing && idx > 0 {
            out.push(Line::default());
        }
        let start = out.len();
        match block {
            MdBlock::Heading { level, spans } => {
                let color = theme.heading_color(*level);
                if let Some(nav) = context.navigation.as_deref_mut() {
                    nav.heading(*level, spans, y + out.len());
                }
                let styled = spans
                    .spans
                    .iter()
                    .map(|s| {
                        Span::styled(s.content.clone(), s.style.patch(theme.heading).fg(color))
                    })
                    .collect::<Vec<_>>();
                wrap_spans(&styled, spans, width, context, origin, out);
            }
            MdBlock::Paragraph(spans) => {
                wrap_spans(&spans.spans, spans, width, context, origin, out)
            }
            MdBlock::Code { lines, lang } => {
                // Opt-in: a ```mermaid / ```structurizr / ```canvas fence is
                // the diagram it describes, rasterised into the document flow
                // in place of the verbatim code rendering.
                if diagrams {
                    if let Some(kind) = diagram_lang(lang) {
                        diagram_rows(&lines.join("\n"), kind, width, cache, out);
                        context.index_block(origin, idx, start..out.len());
                        continue;
                    }
                }
                // The fenced info string's language, shown as a dim caption.
                if !lang.is_empty() {
                    let mut cap: String = lang.chars().take(width).collect();
                    while cap.chars().count() < width {
                        cap.push(' ');
                    }
                    out.push(
                        Line::from(Span::styled(cap, theme.code.patch(theme.code_lang)))
                            .style(theme.code),
                    );
                }
                // Generic, deterministic syntax accents under the code
                // background; one stateful pass so `/* … */` block comments
                // spanning lines stay one comment.
                for mut spans in highlight_block(lines, theme) {
                    let drawn: usize = spans.iter().map(|s| s.content.chars().count()).sum();
                    if drawn < width {
                        spans.push(Span::styled(" ".repeat(width - drawn), theme.code));
                    }
                    out.push(Line::from(clip_spans(spans, width)).style(theme.code));
                }
            }
            MdBlock::Footnote { key, body } => {
                if let Some(nav) = context.navigation.as_deref_mut() {
                    nav.footnotes.entry(key.clone()).or_insert(y + out.len());
                }
                wrap_spans(&body.spans, body, width, context, origin, out);
            }
            MdBlock::Quote(note, inner) => {
                let rail = note.map_or(theme.quote, |category| theme.quote.fg(category.color()));
                if let Some(category) = note {
                    out.push(Line::from(Span::styled(
                        format!("│ {}", category.title()),
                        rail.patch(theme.strong),
                    )));
                }
                let rail_w = 2.min(width);
                let mut sub = Vec::new();
                layout_blocks(
                    inner,
                    width.saturating_sub(rail_w),
                    spacing,
                    context,
                    (x + 2, y + out.len()),
                    &mut sub,
                );
                for line in sub {
                    let mut spans = vec![Span::styled("│ ", rail)];
                    spans.extend(line.spans);
                    out.push(Line::from(spans));
                }
            }
            MdBlock::List {
                ordered,
                start,
                items,
                loose,
            } => {
                for (n, item) in items.iter().enumerate() {
                    // A loose list breathes: a blank spacer row between items.
                    if *loose && n > 0 {
                        out.push(Line::default());
                    }
                    let label = if let Some(task) = item.task {
                        if let Some(nav) = context.navigation.as_deref_mut() {
                            nav.tasks.push(DocumentTask {
                                row: y + out.len(),
                                column: x,
                                checked: task.checked,
                                byte: task.byte,
                            });
                        }
                        if task.checked {
                            "☑ ".to_owned()
                        } else {
                            "☐ ".to_owned()
                        }
                    } else if *ordered {
                        format!("{}. ", start.saturating_add(n as u64))
                    } else {
                        "• ".to_owned()
                    };
                    let pad = " ".repeat(label.chars().count());
                    let mut sub = Vec::new();
                    // A list item's blocks are laid out tight internally; the
                    // list's own looseness adds the inter-item spacer above.
                    layout_blocks(
                        &item.blocks,
                        width.saturating_sub(label.chars().count()),
                        *loose,
                        context,
                        (x + label.chars().count(), y + out.len()),
                        &mut sub,
                    );
                    if sub.is_empty() && item.task.is_some() {
                        sub.push(Line::default());
                    }
                    for (k, line) in sub.into_iter().enumerate() {
                        let lead = if k == 0 { label.clone() } else { pad.clone() };
                        let mut spans = vec![Span::styled(lead, theme.marker)];
                        spans.extend(line.spans);
                        out.push(Line::from(spans));
                    }
                }
            }
            MdBlock::Table {
                aligns,
                header,
                rows,
            } => layout_table(aligns, header, rows, width, context, origin, out),
            MdBlock::Rule => {
                out.push(Line::from(Span::styled("─".repeat(width), theme.rule)));
            }
        }
        context.index_block(origin, idx, start..out.len());
    }
}

// ---------------------------------------------------------------------------
// Embedded diagrams (opt-in via `Markdown::diagrams`)
// ---------------------------------------------------------------------------

/// Which sibling diagram widget a fenced block's info string selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagramKind {
    Mermaid,
    Structurizr,
    JsonCanvas,
}

/// Maps a fenced info string's first word to the diagram renderer it selects,
/// or `None` for a non-diagram language (which stays a verbatim code block).
/// The mapping mirrors `rstui_ai::diagram::DiagramLanguage` so an agent's
/// ```` ```mermaid ````/```` ```structurizr ````/```` ```canvas ```` renders
/// identically whether it is lifted out of a turn or left inside the prose.
fn diagram_lang(info: &str) -> Option<DiagramKind> {
    let name = info.trim();
    let named = |names: &[&str]| names.iter().any(|s| name.eq_ignore_ascii_case(s));
    if named(&["mermaid", "mmd"]) {
        Some(DiagramKind::Mermaid)
    } else if named(&["structurizr", "c4", "dsl", "workspace"]) {
        Some(DiagramKind::Structurizr)
    } else if named(&["canvas", "jsoncanvas"]) {
        Some(DiagramKind::JsonCanvas)
    } else {
        None
    }
}

/// Scratch-buffer height when rasterising an embedded diagram: a fixed,
/// generous bound (trailing blank rows are trimmed after) so a hostile
/// diagram cannot drive an unbounded allocation — totality over adversarial
/// input, the same bound `rstui_ai::stream_markdown` uses for an inline
/// Mermaid.
const DIAGRAM_MAX_ROWS: u16 = 512;

/// Appends one embedded diagram's display rows to `out`. With a
/// [`DiagramCache`] the rows are memoised by `(source, width)` so the
/// expensive [`rasterise_diagram`] runs once per width, not every frame;
/// without one it is computed fresh every call (the original, unchanged
/// behaviour). A hit and a miss append byte-identical lines — both go
/// through [`rasterise_diagram`] — so the cache is a transparent,
/// purely-additive optimisation.
fn diagram_rows(
    source: &str,
    kind: DiagramKind,
    width: usize,
    cache: Option<&DiagramCache>,
    out: &mut Vec<Line<'static>>,
) {
    let Ok(w) = u16::try_from(width) else { return };
    if w == 0 {
        return;
    }
    match cache {
        Some(c) => out.extend(
            c.resolve(source, w, || rasterise_diagram(source, kind, w))
                .iter()
                .cloned(),
        ),
        None => out.append(&mut rasterise_diagram(source, kind, w)),
    }
}

/// Rasterises one embedded diagram into display rows: dispatch the fence
/// language to the matching draw-only widget, render it into a scratch
/// `w`×[`DIAGRAM_MAX_ROWS`] buffer, then read the cells back as styled
/// (coalesced) [`Line`]s with the centred canvas's leading/trailing blank
/// band trimmed. Deterministic and side-effect-free (a pure function of
/// `(source, kind, w)` — which is exactly why a [`DiagramCache`] can
/// memoise it) — the same scratch-buffer bridge [`Markdown::link_regions`]
/// and `rstui_ai::stream_markdown` use — and total: an unparseable diagram
/// is the underlying widget's own visible placeholder, never a panic, and
/// an empty band yields one row so `lines()` stays stable.
fn rasterise_diagram(source: &str, kind: DiagramKind, w: u16) -> Vec<Line<'static>> {
    let mut scratch = Buffer::empty(Rect::new(0, 0, w, DIAGRAM_MAX_ROWS));
    let area = scratch.area();
    match kind {
        DiagramKind::Mermaid => Mermaid::new(source).render(area, &mut scratch),
        DiagramKind::Structurizr => Structurizr::new(source).render(area, &mut scratch),
        DiagramKind::JsonCanvas => JsonCanvas::new(source).render(area, &mut scratch),
    }
    // Crop before allocating span strings. A small diagram typically
    // occupies only a handful of the scratch grid's 512 rows.
    let cells = scratch.cells();
    let Some(first) = cells.iter().position(|c| !c.symbol.is_whitespace()) else {
        return vec![Line::default()];
    };
    let last = cells
        .iter()
        .rposition(|c| !c.symbol.is_whitespace())
        .unwrap_or(first);
    let width = usize::from(w);
    cells[first / width * width..(last / width + 1) * width]
        .chunks_exact(width)
        .map(Line::from_cells)
        .collect()
}

/// A common cross-language keyword core for the code-block highlight — a
/// reading aid, not a parser, so a word that is a keyword in *some* mainstream
/// language is accented. Sorted for `binary_search`.
const CODE_KEYWORDS: &[&str] = &[
    "abstract",
    "and",
    "as",
    "async",
    "await",
    "begin",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "crate",
    "def",
    "default",
    "delete",
    "do",
    "double",
    "dyn",
    "else",
    "end",
    "enum",
    "export",
    "extends",
    "extern",
    "false",
    "final",
    "finally",
    "float",
    "fn",
    "for",
    "from",
    "function",
    "if",
    "impl",
    "implements",
    "import",
    "in",
    "int",
    "interface",
    "is",
    "lambda",
    "let",
    "match",
    "mod",
    "move",
    "mut",
    "new",
    "nil",
    "none",
    "not",
    "null",
    "or",
    "override",
    "package",
    "private",
    "protected",
    "pub",
    "public",
    "ref",
    "return",
    "self",
    "static",
    "string",
    "struct",
    "super",
    "switch",
    "then",
    "this",
    "throw",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "unsafe",
    "use",
    "var",
    "virtual",
    "void",
    "where",
    "while",
    "yield",
];

/// Stateful generic syntax highlight for a fenced/indented code block: one
/// left-to-right pass per line carrying `/* … */` block-comment state across
/// lines. Strings (`"`/`'`/`` ` `` with `\` escapes), numbers, `//` and
/// leading-`#` line comments, block comments, and the [`CODE_KEYWORDS`] core
/// are accented over [`MarkdownTheme::code`]; everything else stays base.
fn highlight_block(lines: &[String], theme: &MarkdownTheme) -> Vec<Vec<Span<'static>>> {
    let mut in_block = false;
    lines
        .iter()
        .map(|line| {
            let mut spans = Vec::new();
            highlight_runs(line, theme, &mut in_block, |text, style| {
                spans.push(Span::styled(text.to_owned(), style))
            });
            spans
        })
        .collect()
}

// ASCII delimiters can be found in UTF-8 without first collecting the
// line into chars. Only split at a delimiter or at a complete ASCII token.
fn highlight_runs(
    line: &str,
    theme: &MarkdownTheme,
    in_block: &mut bool,
    mut emit: impl FnMut(&str, Style),
) {
    let base = theme.code;
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut plain = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let tail = bytes.get(i + 1).copied();
        let start = i;
        let style = if *in_block || (b == b'/' && tail == Some(b'*')) {
            if !*in_block {
                i += 2;
            }
            if let Some(n) = line[i..].find("*/") {
                i += n + 2;
                *in_block = false;
            } else {
                i = bytes.len();
                *in_block = true;
            }
            base.patch(theme.code_comment)
        } else if (b == b'/' && tail == Some(b'/')) || (b == b'#' && line[..i].trim().is_empty()) {
            i = bytes.len();
            base.patch(theme.code_comment)
        } else if matches!(b, b'"' | b'\'' | b'`') {
            i += 1;
            while i < bytes.len() {
                let ch = bytes[i];
                i += 1;
                if ch == b'\\' && i < bytes.len() {
                    i += 1;
                } else if ch == b {
                    break;
                }
            }
            base.patch(theme.code_string)
        } else if b.is_ascii_digit() {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'.' | b'_'))
            {
                i += 1;
            }
            base.patch(theme.code_number)
        } else if b.is_ascii_alphabetic() || b == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &bytes[start..i];
            if CODE_KEYWORDS
                .binary_search_by(|kw| kw.bytes().cmp(word.iter().map(u8::to_ascii_lowercase)))
                .is_ok()
            {
                base.patch(theme.code_keyword)
            } else {
                base
            }
        } else {
            i += 1;
            continue;
        };
        if plain < start {
            emit(&line[plain..start], base);
        }
        emit(&line[start..i], style);
        plain = i;
    }
    if plain < line.len() {
        emit(&line[plain..], base);
    }
}

/// Truncates `spans` to at most `width` columns, dropping/clipping the span
/// that crosses the edge.
fn clip_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
    let mut out = Vec::with_capacity(spans.len());
    let mut used = 0;
    for s in spans {
        if used >= width {
            break;
        }
        let w = s.content.chars().count();
        if used + w <= width {
            used += w;
            out.push(s);
        } else {
            let take = width - used;
            let clipped: String = s.content.chars().take(take).collect();
            out.push(Span::styled(clipped, s.style));
            used = width;
        }
    }
    out
}

/// The display width of a cell: the `char` count across its spans.
/// Clips/pads a cell's spans to exactly `colw` columns under `align`. Padding
/// is unstyled spaces so only the text carries the cell's own styling.
fn fit_cell(spans: &[Span<'static>], colw: usize, align: Alignment) -> (Vec<Span<'static>>, usize) {
    let mut cells: Vec<(char, Style)> = spans
        .iter()
        .flat_map(|s| s.content.chars().map(|c| (c, s.style)))
        .collect();
    cells.truncate(colw);
    let pad = colw - cells.len();
    let (left, right) = match align {
        Alignment::Left => (0, pad),
        Alignment::Right => (pad, 0),
        Alignment::Center => (pad / 2, pad - pad / 2),
    };
    let mut row: Vec<(char, Style)> = Vec::with_capacity(colw);
    row.extend((0..left).map(|_| (' ', Style::new())));
    row.extend(cells);
    row.extend((0..right).map(|_| (' ', Style::new())));
    (group_cells(&row), left)
}

/// Renders a parsed table as a width-fitted box-drawing grid. Column widths
/// are the natural content widths, scaled down proportionally (never below 1,
/// clipping cell text) only when the grid would exceed `width`; a narrower
/// table is left at its natural size rather than stretched.
fn layout_table(
    aligns: &[Alignment],
    header: &[Inline],
    rows: &[Vec<Inline>],
    width: usize,
    context: &mut LayoutContext<'_>,
    origin: (usize, usize),
    out: &mut Vec<Line<'static>>,
) {
    let theme = context.theme;
    let ncols = aligns.len();
    // Each column costs colw + 2 padding spaces; plus one vertical rule
    // between/around columns (ncols + 1). Too narrow for even 1-wide columns:
    // skip rather than draw a broken grid.
    let overhead = (ncols + 1) + 2 * ncols;
    if ncols == 0 || width <= overhead {
        return;
    }
    let mut colw: Vec<usize> = (0..ncols)
        .map(|c| {
            let h = header[c].len;
            rows.iter()
                .map(|r| r[c].len)
                .chain([h])
                .max()
                .unwrap_or(1)
                .max(1)
        })
        .collect();
    let avail = width - overhead;
    let natural: usize = colw.iter().sum();
    if natural > avail {
        let sum = natural.max(1);
        for w in &mut colw {
            *w = (*w * avail / sum).max(1);
        }
        // Flooring can leave us a hair over; trim the widest deterministically.
        while colw.iter().sum::<usize>() > avail {
            let max = *colw.iter().max().unwrap();
            let i = colw.iter().position(|&w| w == max).unwrap();
            colw[i] -= 1;
        }
    }

    let rule = |left: char, mid: char, right: char| -> Line<'static> {
        let mut s = String::new();
        s.push(left);
        for (c, w) in colw.iter().enumerate() {
            s.push_str(&"─".repeat(w + 2));
            s.push(if c + 1 == ncols { right } else { mid });
        }
        Line::from(Span::styled(s, theme.rule))
    };
    let mut content_row = |cells: &[Inline], header: bool, row: usize| -> Line<'static> {
        let mut spans = Vec::new();
        let mut x = origin.0 + 2;
        for c in 0..ncols {
            spans.push(Span::styled("│ ", theme.rule));
            let styled: Vec<Span<'static>> = if header {
                cells[c]
                    .spans
                    .iter()
                    .map(|s| Span::styled(s.content.clone(), s.style.patch(theme.strong)))
                    .collect()
            } else {
                cells[c].spans.clone()
            };
            let (parts, left) = fit_cell(&styled, colw[c], aligns[c]);
            if let Some(nav) = context.navigation.as_deref_mut() {
                nav.include(&cells[c], 0..colw[c], origin.1 + row, x + left);
            }
            x += colw[c] + 3;
            spans.extend(parts);
            spans.push(Span::styled(" ", theme.rule));
        }
        spans.push(Span::styled("│", theme.rule));
        Line::from(spans)
    };

    out.push(rule('┌', '┬', '┐'));
    out.push(content_row(header, true, out.len()));
    out.push(rule('├', '┼', '┤'));
    for r in rows {
        out.push(content_row(r, false, out.len()));
    }
    out.push(rule('└', '┴', '┘'));
}

/// Word-wraps `spans` to `width`, each row prefixed by `prefix`. Wrapping is
/// done on resolved `(char, style)` cells (the same approach
/// [`Paragraph`](crate::Paragraph) uses) and rebuilt into per-row spans by
/// grouping equal styles, so emphasis runs survive a line break. A `\n` cell
/// (an HTML `<br>` hard break) ends the current visual row outright; an empty
/// segment between two breaks still occupies a row, so `<br><br>` leaves a
/// blank line just as a blank source line does.
fn wrap_spans(
    spans: &[Span<'static>],
    source: &Inline,
    width: usize,
    context: &mut LayoutContext<'_>,
    origin: (usize, usize),
    out: &mut Vec<Line<'static>>,
) {
    let avail = width.max(1);
    let cells: Vec<(char, Style)> = spans
        .iter()
        .flat_map(|s| s.content.chars().map(move |c| (c, s.style)))
        .collect();
    let mut start = 0;
    for idx in 0..=cells.len() {
        if idx == cells.len() || cells[idx].0 == '\n' {
            wrap_segment(&cells[start..idx], avail, |a, b| {
                let range = (start + a)..(start + b);
                if let Some(nav) = context.navigation.as_deref_mut() {
                    nav.include(source, range.clone(), origin.1 + out.len(), origin.0);
                }
                out.push(Line::from(group_cells(&cells[range])));
            });
            start = idx + 1;
        }
    }
}

/// Emit the visible ranges of each wrapped row, excluding trimmed whitespace.
fn wrap_segment(cells: &[(char, Style)], avail: usize, mut emit: impl FnMut(usize, usize)) {
    let mut start = 0;
    let mut end = 0;
    let mut flush = |start: usize, mut end: usize| {
        while end > start && cells[end - 1].0.is_whitespace() {
            end -= 1;
        }
        emit(start, end);
    };
    for token in cells.chunk_by(|a, b| a.0.is_whitespace() == b.0.is_whitespace()) {
        let ws = token[0].0.is_whitespace();
        if ws && start == end {
            start += token.len();
            end = start;
            continue;
        }
        if end - start + token.len() > avail && (ws || token.len() <= avail) {
            flush(start, end);
            start = end;
            if ws {
                start += token.len();
            }
        }
        end += token.len();
        while end - start > avail {
            flush(start, start + avail);
            start += avail;
        }
    }
    flush(start, end);
}

/// Groups consecutive equal-style cells back into spans.
fn group_cells(cells: &[(char, Style)]) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    append_groups(&mut out, cells);
    out
}

fn append_groups(out: &mut Vec<Span<'static>>, cells: &[(char, Style)]) {
    for run in cells.chunk_by(|a, b| a.1 == b.1) {
        let mut label = String::with_capacity(run.len());
        label.extend(run.iter().map(|(c, _)| *c));
        out.push(Span::styled(label, run[0].1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::Position;

    #[test]
    fn short_plain_rows_match_full_layout_even_on_styled_backgrounds() {
        for src in ["Hi", "two  words", "1 2", " a", "trailing ", "a*b*", ""] {
            for width in [1, 6, 10, 20] {
                for scroll in [0, 1] {
                    let area = Rect::new(1, 2, width, 3);
                    let style = Style::new().bg(Color::Blue);
                    let mut expected = Buffer::empty(area);
                    expected.set_style(area, style);
                    let md = Markdown::new(src).style(style).scroll(scroll);
                    let lines = md.lines(width);
                    assert_eq!(md.line_count(width), lines.len());
                    for (i, line) in lines.iter().skip(scroll as usize).take(3).enumerate() {
                        line.render_with_style(
                            Rect::new(1, 2 + i as u16, width, 1),
                            &mut expected,
                            style,
                        );
                    }
                    let mut actual = Buffer::empty(area);
                    md.render(area, &mut actual);
                    assert_eq!(actual.cells(), expected.cells(), "{src} {width} {scroll}");
                }
            }
        }
    }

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

    fn span_text(spans: &[Span<'static>]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn heading_is_bold_and_colored_per_level() {
        let blocks = parse_blocks("## Hello");
        assert_eq!(
            blocks,
            vec![MdBlock::Heading {
                level: 2,
                spans: Inline::plain("Hello"),
            }]
        );
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
        Markdown::new("## Hello").render(buf.area(), &mut buf);
        let cell = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(cell.symbol, 'H');
        assert!(cell.modifier.contains(Modifier::BOLD));
        assert_eq!(cell.fg, Color::Cyan);
    }

    #[test]
    fn closing_hashes_and_trailing_space_are_trimmed() {
        let blocks = parse_blocks("# Title ###");
        assert_eq!(
            blocks,
            vec![MdBlock::Heading {
                level: 1,
                spans: Inline::plain("Title"),
            }]
        );
    }

    #[test]
    fn strong_emphasis_and_code_resolve_to_styled_spans() {
        let s = parse_inline("a **b** c *d* `e`");
        assert_eq!(span_text(&s), "a b c d e");
        assert!(
            s.iter()
                .any(|x| x.content == "b" && x.style.add_modifier.contains(Modifier::BOLD))
        );
        assert!(
            s.iter()
                .any(|x| x.content == "d" && x.style.add_modifier.contains(Modifier::ITALIC))
        );
        assert!(
            s.iter()
                .any(|x| x.content == "e" && x.style.fg == Some(Color::Yellow))
        );
    }

    #[test]
    fn nested_emphasis_inside_strong() {
        let s = parse_inline("**a *b* c**");
        assert_eq!(span_text(&s), "a b c");
        let b = s.iter().find(|x| x.content == "b").unwrap();
        assert!(b.style.add_modifier.contains(Modifier::BOLD));
        assert!(b.style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn underscore_does_not_emphasize_inside_a_word() {
        let s = parse_inline("call snake_case_name now");
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].content, "call snake_case_name now");
        assert!(!s[0].style.add_modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn backslash_escapes_punctuation() {
        let s = parse_inline(r"not \*bold\* here");
        assert_eq!(span_text(&s), "not *bold* here");
        assert!(
            s.iter()
                .all(|x| !x.style.add_modifier.contains(Modifier::BOLD))
        );
    }

    #[test]
    fn code_span_is_literal_and_strips_one_padding_space() {
        let s = parse_inline("x `a*b*c` y");
        let code = s
            .iter()
            .find(|x| x.style.fg == Some(Color::Yellow))
            .unwrap();
        assert_eq!(code.content, "a*b*c");
        let padded = parse_inline("`` ` ``");
        assert_eq!(padded[0].content, "`");
    }

    #[test]
    fn fenced_code_block_keeps_text_verbatim_and_fills_width() {
        // A bare fence (no language) has no caption; glyphs are verbatim
        // (syntax highlight is colour-only) and the row is width-padded.
        let out = lines(Markdown::new("```\nlet x=*y*;\n```"), 12, 1);
        assert_eq!(out, "let x=*y*;  \n");
        // A language fence shows a dim caption row, then the code; the code
        // row's trailing pad still carries the code background.
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 2));
        Markdown::new("```rust\nfn f(){}\n```").render(buf.area(), &mut buf);
        assert_eq!(buf.get(Position::new(0, 0)).unwrap().symbol, 'r'); // "rust"
        assert_eq!(buf.get(Position::new(0, 1)).unwrap().symbol, 'f'); // code
        assert_eq!(buf.get(Position::new(11, 1)).unwrap().fg, Color::Yellow);
        // `fn` is highlighted as a keyword (colour-only, glyph unchanged).
        assert_eq!(buf.get(Position::new(0, 1)).unwrap().fg, Color::Blue);
    }

    #[test]
    fn fenced_code_syntax_highlight_accents_tokens_deterministically() {
        // Caption row + a line with a keyword, number, string, comment.
        let src = "```js\nlet n = 42 + \"hi\"; // note\n```";
        let mut buf = Buffer::empty(Rect::new(0, 0, 32, 2));
        Markdown::new(src).render(buf.area(), &mut buf);
        let row1: String = (0..32)
            .map(|x| buf.get(Position::new(x, 1)).unwrap().symbol)
            .collect();
        // Glyphs are verbatim (highlight is colour-only).
        assert!(row1.starts_with("let n = 42 + \"hi\"; // note"));
        let fg = |x| buf.get(Position::new(x, 1)).unwrap().fg;
        assert_eq!(fg(0), Color::Blue); // `let` keyword
        assert_eq!(fg(8), Color::Magenta); // `42` number
        assert_eq!(fg(13), Color::Green); // string `"`
        assert_eq!(fg(19), Color::DarkGray); // `//` comment
        // The caption row shows the language.
        let cap: String = (0..2)
            .map(|x| buf.get(Position::new(x, 0)).unwrap().symbol)
            .collect();
        assert_eq!(cap, "js");
    }

    #[test]
    fn block_quote_draws_a_rail_and_nests() {
        assert_eq!(lines(Markdown::new("> hi"), 6, 1), "│ hi  \n");
        assert_eq!(lines(Markdown::new("> > deep"), 9, 1), "│ │ deep \n");
    }

    #[test]
    fn bullet_and_ordered_lists_render_markers() {
        assert_eq!(lines(Markdown::new("- a\n- b"), 4, 2), "• a \n• b \n");
        assert_eq!(lines(Markdown::new("3. x\n4. y"), 5, 2), "3. x \n4. y \n");
    }

    #[test]
    fn nested_list_indents_under_its_parent() {
        let src = "- top\n  - child";
        let out = lines(Markdown::new(src), 10, 2);
        // Tight list: the nested item sits directly under its parent, indented
        // by the parent marker's width — no blank spacer between them.
        assert_eq!(out, "• top     \n  • child \n");
    }

    #[test]
    fn a_blank_line_ends_the_list_so_a_following_block_is_not_swallowed() {
        // Regression: `2.\n\n---` once absorbed the rule as lazy continuation
        // of item 2; the blank line must end the list cleanly.
        let blocks = parse_blocks("1. a\n2. b\n\n---");
        assert_eq!(blocks.len(), 2);
        assert!(matches!(blocks[0], MdBlock::List { .. }));
        assert_eq!(blocks[1], MdBlock::Rule);
    }

    #[test]
    fn thematic_break_fills_the_width_and_is_not_a_list() {
        assert_eq!(lines(Markdown::new("---"), 4, 1), "────\n");
        assert_eq!(lines(Markdown::new("* * *"), 4, 1), "────\n");
    }

    #[test]
    fn gfm_table_renders_a_box_drawing_grid() {
        let src = "| A | B |\n| --- | --- |\n| 1 | 2 |";
        assert_eq!(
            lines(Markdown::new(src), 9, 5),
            "┌───┬───┐\n│ A │ B │\n├───┼───┤\n│ 1 │ 2 │\n└───┴───┘\n"
        );
    }

    #[test]
    fn delimiter_row_sets_per_column_alignment() {
        let blocks = parse_blocks("| l | c | r |\n| :-- | :-: | --: |\n| a | b | c |");
        match &blocks[0] {
            MdBlock::Table { aligns, .. } => assert_eq!(
                aligns,
                &[Alignment::Left, Alignment::Center, Alignment::Right]
            ),
            other => panic!("expected a table, got {other:?}"),
        }
        // Right alignment pushes a short value to the cell's right edge.
        assert_eq!(
            lines(Markdown::new("| ab |\n| --: |\n| z |"), 6, 5),
            "┌────┐\n│ ab │\n├────┤\n│  z │\n└────┘\n"
        );
    }

    #[test]
    fn ragged_rows_are_padded_to_the_column_count() {
        let src = "| A | B |\n|---|---|\n| 1 |";
        assert_eq!(
            lines(Markdown::new(src), 9, 5),
            "┌───┬───┐\n│ A │ B │\n├───┼───┤\n│ 1 │   │\n└───┴───┘\n"
        );
    }

    #[test]
    fn a_pipe_line_without_a_delimiter_row_is_just_a_paragraph() {
        // No table without the `---` delimiter row: this stays literal text.
        assert_eq!(lines(Markdown::new("a | b"), 5, 1), "a | b\n");
    }

    #[test]
    fn table_cells_are_inline_parsed() {
        // `code` inside a body cell keeps the code style.
        let mut buf = Buffer::empty(Rect::new(0, 0, 9, 5));
        Markdown::new("| h |\n|---|\n| `c` |").render(buf.area(), &mut buf);
        // Row 3 (data) col content: "│ c │" → 'c' at x=2.
        let cell = buf.get(Position::new(2, 3)).unwrap();
        assert_eq!(cell.symbol, 'c');
        assert_eq!(cell.fg, Color::Yellow);
    }

    #[test]
    fn table_columns_shrink_to_fit_a_narrow_area() {
        // Natural width far exceeds the area; columns scale down, never panic.
        let src = "| long header | another |\n|---|---|\n| value one | value two |";
        let out = lines(Markdown::new(src), 16, 5);
        // Every rendered row is clipped to the 16-cell area, grid stays intact.
        assert!(out.lines().all(|l| l.chars().count() == 16));
        assert!(out.starts_with('┌'));
    }

    #[test]
    fn link_renders_only_the_label_and_registers_the_href() {
        let md = Markdown::new("see [the docs](https://example.com/d) now");
        assert_eq!(
            md.links(),
            vec![Link::new("the docs", "https://example.com/d")]
        );
        // The href never reaches the glyphs — only the label is drawn.
        assert_eq!(
            lines(Markdown::new("[the docs](https://example.com/d)"), 8, 1),
            "the docs\n"
        );
        // The label carries the link style (underlined cyan).
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        Markdown::new("[the docs](x)").render(buf.area(), &mut buf);
        let cell = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(cell.symbol, 't');
        assert_eq!(cell.fg, Color::Cyan);
        assert!(cell.modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn autolink_url_and_email_register_targets() {
        assert_eq!(
            Markdown::new("ping <https://a.test/x>").links(),
            vec![Link::new("https://a.test/x", "https://a.test/x")]
        );
        // A bare email autolink gets a `mailto:` href, label unchanged.
        assert_eq!(
            Markdown::new("mail <her@a.test>").links(),
            vec![Link::new("her@a.test", "mailto:her@a.test")]
        );
    }

    #[test]
    fn link_label_keeps_inline_formatting_but_registry_is_plain() {
        let md = Markdown::new("[**bold** word](u)");
        // Registry label is the rendered plain text (markup stripped).
        assert_eq!(md.links(), vec![Link::new("bold word", "u")]);
        // …while the rendered label keeps the bold run.
        let spans = parse_inline("[**bold** word](u)");
        assert!(
            spans.iter().any(
                |s| s.content.contains("bold") && s.style.add_modifier.contains(Modifier::BOLD)
            )
        );
    }

    #[test]
    fn an_escaped_bracket_is_not_a_link() {
        let md = Markdown::new(r"\[not a link](x)");
        assert!(md.links().is_empty());
        // Width wide enough that the (unwrapped) literal stays on one row.
        assert_eq!(lines(md, 16, 1), "[not a link](x) \n");
    }

    #[test]
    fn links_are_collected_in_reading_order_across_blocks() {
        let src = "# [h](1)\n\npara [p](2)\n\n- [l](3)\n\n| [t](4) |\n| --- |\n| x |";
        assert_eq!(
            Markdown::new(src).links(),
            vec![
                Link::new("h", "1"),
                Link::new("p", "2"),
                Link::new("l", "3"),
                Link::new("t", "4"),
            ]
        );
        assert!(Markdown::new("no links here").links().is_empty());
    }

    #[test]
    fn focused_link_gets_the_selection_style_on_only_that_link() {
        let src = "[a](1) and [b](2)";
        let mut buf = Buffer::empty(Rect::new(0, 0, 9, 1));
        Markdown::new(src)
            .focused_link(1)
            .render(buf.area(), &mut buf);
        let a = buf.get(Position::new(0, 0)).unwrap(); // link 0: "a"
        let b = buf.get(Position::new(6, 0)).unwrap(); // link 1: "b" (focused)
        assert_eq!((a.symbol, b.symbol), ('a', 'b'));
        // Both are links (underlined); only the focused one is reversed.
        assert!(a.modifier.contains(Modifier::UNDERLINED));
        assert!(!a.modifier.contains(Modifier::REVERSED));
        assert!(b.modifier.contains(Modifier::UNDERLINED));
        assert!(b.modifier.contains(Modifier::REVERSED));
        // Focus is purely visual: the registry is unchanged.
        assert_eq!(
            Markdown::new(src).focused_link(1).links(),
            vec![Link::new("a", "1"), Link::new("b", "2")]
        );
    }

    #[test]
    fn an_out_of_range_focused_link_highlights_nothing() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        // Index 9 with one link: no panic, no reversed cell.
        Markdown::new("[a](1)")
            .focused_link(9)
            .render(buf.area(), &mut buf);
        assert!((0..3).all(|x| {
            !buf.get(Position::new(x, 0))
                .unwrap()
                .modifier
                .contains(Modifier::REVERSED)
        }));
    }

    #[test]
    fn focus_index_is_the_document_registry_order() {
        // Link 2 ("third") spans two blocks of preceding links; focusing it
        // must land on "third", proving the index is the global reading order.
        let src = "[one](1) [two](2)\n\nthen [three](3)";
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 3));
        Markdown::new(src)
            .focused_link(2)
            .render(buf.area(), &mut buf);
        // Row 0 "one two", row 1 blank spacer, row 2 "then three".
        let t = buf.get(Position::new(5, 2)).unwrap();
        assert_eq!(t.symbol, 't'); // "three" starts at col 5 of "then three"
        assert!(t.modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn link_regions_locate_every_label_in_screen_space() {
        // "a and bb" → 'a'@0 (link 0), " and " @1..6, "bb"@6..8 (link 1).
        let area = Rect::new(0, 0, 12, 1);
        let regions = Markdown::new("[a](1) and [bb](2)").link_regions(area);
        assert_eq!(
            regions,
            vec![
                LinkRegion {
                    index: 0,
                    rect: Rect::new(0, 0, 1, 1)
                },
                LinkRegion {
                    index: 1,
                    rect: Rect::new(6, 0, 2, 1)
                },
            ]
        );
    }

    #[test]
    fn link_at_maps_a_click_to_its_link_and_misses_plain_text() {
        let md = Markdown::new("[a](1) and [bb](2)");
        let area = Rect::new(0, 0, 12, 1);
        assert_eq!(md.link_at(Position::new(0, 0), area), Some(0));
        assert_eq!(md.link_at(Position::new(7, 0), area), Some(1)); // 2nd 'b'
        assert_eq!(md.link_at(Position::new(3, 0), area), None); // inside "and"
        // The reducer's one-liner: click → LinkActivation.
        let act = md
            .link_at(Position::new(6, 0), area)
            .and_then(|i| md.links().get(i).map(|l| l.activate(i)));
        assert_eq!(act, Some(md.links()[1].activate(1)));
    }

    #[test]
    fn link_activation_at_resolves_in_one_call_with_no_desync() {
        let md = Markdown::new("[a](1) and [bb](2)");
        let area = Rect::new(0, 0, 12, 1);

        // One call resolves a hit straight to (index, href).
        assert_eq!(
            md.link_activation_at(Position::new(0, 0), area),
            Some(md.links()[0].activate(0))
        );
        assert_eq!(
            md.link_activation_at(Position::new(7, 0), area),
            Some(md.links()[1].activate(1))
        );
        // Plain text and a zero area yield nothing (total).
        assert_eq!(md.link_activation_at(Position::new(3, 0), area), None);
        assert_eq!(
            md.link_activation_at(Position::new(0, 0), Rect::new(0, 0, 0, 0)),
            None
        );

        // The no-desync contract: link_activation_at is exactly the manual
        // link_at + links()[i] pattern, and href always matches its index.
        for x in 0..12u16 {
            let p = Position::new(x, 0);
            let manual = md
                .link_at(p, area)
                .and_then(|i| md.links().get(i).map(|l| l.activate(i)));
            assert_eq!(md.link_activation_at(p, area), manual, "x={x}");
            if let Some(act) = md.link_activation_at(p, area) {
                assert_eq!(act.href, md.links()[act.index].href, "href tracks index");
            }
        }
    }

    #[test]
    fn link_regions_are_in_screen_coords_through_a_block() {
        // A bordered block offsets content to (1,1); regions must reflect that.
        let md = Markdown::new("[x](u)").block(Block::bordered());
        let area = Rect::new(0, 0, 8, 3);
        assert_eq!(
            md.link_regions(area),
            vec![LinkRegion {
                index: 0,
                rect: Rect::new(1, 1, 1, 1)
            }]
        );
        assert_eq!(md.link_at(Position::new(1, 1), area), Some(0));
        assert_eq!(md.link_at(Position::new(0, 0), area), None); // the border
    }

    #[test]
    fn a_soft_wrapped_link_keeps_one_index_across_its_rows() {
        // Label wraps to two rows; both regions carry the same registry index.
        let md = Markdown::new("[one two three](u)");
        let regions = md.link_regions(Rect::new(0, 0, 7, 3));
        assert!(regions.len() >= 2);
        assert!(regions.iter().all(|r| r.index == 0));
        assert!(regions.iter().any(|r| r.rect.y == 0) && regions.iter().any(|r| r.rect.y == 1));
    }

    #[test]
    fn no_links_or_zero_area_yields_no_regions() {
        assert!(
            Markdown::new("plain text")
                .link_regions(Rect::new(0, 0, 10, 1))
                .is_empty()
        );
        assert!(
            Markdown::new("[a](b)")
                .link_regions(Rect::new(0, 0, 0, 0))
                .is_empty()
        );
        assert_eq!(
            Markdown::new("[a](b)").link_at(Position::new(0, 0), Rect::new(0, 0, 0, 0)),
            None
        );
    }

    #[test]
    fn image_renders_styled_alt_text_and_is_not_a_link() {
        let md = Markdown::new("see ![a cat](cat.png) here");
        // An image is not activatable, so it never enters the link registry.
        assert!(md.links().is_empty());
        // The alt text stands in for the bitmap, styled with theme.image; the
        // src never reaches the glyphs.
        let out = lines(Markdown::new("![a cat](cat.png)"), 8, 1);
        assert_eq!(out, "a cat   \n");
        let mut buf = Buffer::empty(Rect::new(0, 0, 5, 1));
        Markdown::new("![a cat](cat.png)").render(buf.area(), &mut buf);
        let cell = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(cell.symbol, 'a');
        assert_eq!(cell.fg, Color::Magenta);
        assert!(cell.modifier.contains(Modifier::ITALIC));
    }

    #[test]
    fn indented_code_block_is_verbatim_and_strips_four_spaces() {
        let blocks = parse_blocks("    let x = *y*;");
        assert_eq!(
            blocks,
            vec![MdBlock::Code {
                lines: vec!["let x = *y*;".to_owned()],
                lang: String::new(),
            }]
        );
        // Verbatim: the `*y*` is NOT italicised, and 4 spaces were stripped.
        assert_eq!(
            lines(Markdown::new("    fn f() {}"), 14, 1),
            "fn f() {}     \n"
        );
    }

    #[test]
    fn an_indented_line_after_paragraph_text_stays_in_the_paragraph() {
        // CommonMark: indented code cannot interrupt a paragraph.
        let blocks = parse_blocks("a paragraph\n    still the same paragraph");
        assert_eq!(blocks.len(), 1);
        assert!(matches!(blocks[0], MdBlock::Paragraph(_)));
    }

    #[test]
    fn setext_underlines_make_headings() {
        assert_eq!(
            parse_blocks("Big Title\n==="),
            vec![MdBlock::Heading {
                level: 1,
                spans: Inline::plain("Big Title")
            }]
        );
        assert_eq!(
            parse_blocks("A Sub\n-----"),
            vec![MdBlock::Heading {
                level: 2,
                spans: Inline::plain("A Sub")
            }]
        );
    }

    #[test]
    fn a_dash_underline_after_text_beats_the_thematic_break() {
        // `para` then `---` is a setext H2, not a paragraph + rule…
        assert_eq!(
            parse_blocks("para\n---"),
            vec![MdBlock::Heading {
                level: 2,
                spans: Inline::plain("para")
            }]
        );
        // …but a standalone `---` (no preceding paragraph) is still a rule.
        assert_eq!(parse_blocks("---"), vec![MdBlock::Rule]);
        // And a blank line between text and `---` breaks the setext link.
        assert_eq!(
            parse_blocks("para\n\n---"),
            vec![MdBlock::Paragraph(Inline::plain("para")), MdBlock::Rule]
        );
    }

    #[test]
    fn html_entities_are_decoded_named_and_numeric() {
        let s = parse_inline("a &amp; b &lt;x&gt; &#65; &#x42; &copy;");
        assert_eq!(span_text(&s), "a & b <x> A B ©");
    }

    #[test]
    fn html_comments_are_removed_and_unknown_tags_stripped() {
        assert_eq!(lines(Markdown::new("x<!-- hide -->y"), 3, 1), "xy \n");
        assert_eq!(
            lines(Markdown::new("<span class=\"k\">hi</span>"), 4, 1),
            "hi  \n"
        );
    }

    #[test]
    fn html_formatting_tags_map_to_markdown_styling() {
        let s = parse_inline("<b>B</b> <i>I</i> <code>c*d*</code>");
        assert!(
            s.iter()
                .any(|x| x.content == "B" && x.style.add_modifier.contains(Modifier::BOLD))
        );
        assert!(
            s.iter()
                .any(|x| x.content == "I" && x.style.add_modifier.contains(Modifier::ITALIC))
        );
        // <code> is a literal code span: the inner *d* is not italicised.
        let code = s
            .iter()
            .find(|x| x.style.fg == Some(Color::Yellow))
            .unwrap();
        assert_eq!(code.content, "c*d*");
    }

    #[test]
    fn html_br_is_a_hard_line_break_and_code_keeps_entities_literal() {
        assert_eq!(lines(Markdown::new("a<br>b"), 3, 2), "a  \nb  \n");
        // No entity decoding inside a code span.
        let s = parse_inline("`&amp;`");
        assert_eq!(s[0].content, "&amp;");
    }

    #[test]
    fn reference_links_full_collapsed_and_shortcut_resolve() {
        // Full, collapsed, and shortcut forms all resolve to the same link.
        for src in [
            "[t][r]\n\n[r]: http://e.com",
            "[t][]\n\n[t]: http://e.com",
            "[t]\n\n[t]: http://e.com",
        ] {
            assert_eq!(
                Markdown::new(src).links(),
                vec![Link::new("t", "http://e.com")],
                "src = {src:?}"
            );
        }
        // Label matching is case-insensitive and whitespace-collapsed.
        assert_eq!(
            Markdown::new("[Click Here][My  Ref]\n\n[my ref]: u").links(),
            vec![Link::new("Click Here", "u")]
        );
    }

    #[test]
    fn an_unresolved_reference_renders_literally_and_is_no_link() {
        let md = Markdown::new("see [text][missing] end");
        assert!(md.links().is_empty());
        assert_eq!(lines(md, 20, 1), "see [text][missing] \n");
    }

    #[test]
    fn reference_image_resolves_and_definition_is_not_rendered() {
        let md = Markdown::new("![a logo][l]\n\n[l]: logo.png");
        // An image is not a link…
        assert!(md.links().is_empty());
        // …its alt stands in (styled), and the definition line renders nothing.
        let out = lines(md, 7, 1);
        assert_eq!(out, "a logo \n");
    }

    #[test]
    fn a_definition_inside_a_code_fence_is_not_a_definition() {
        // The fenced `[x]: y` is code, so `[x]` stays an unresolved literal.
        let md = Markdown::new("```\n[x]: http://e.com\n```\n\n[x]");
        assert!(md.links().is_empty());
    }

    #[test]
    fn loose_lists_get_inter_item_spacers_tight_lists_do_not() {
        // Tight: no blank line between items → compact.
        assert_eq!(lines(Markdown::new("- a\n- b"), 4, 2), "• a \n• b \n");
        // Loose: a blank line between items → a spacer row between them.
        assert_eq!(
            lines(Markdown::new("- a\n\n- b"), 4, 3),
            "• a \n    \n• b \n"
        );
    }

    #[test]
    fn a_multi_block_item_makes_the_list_loose() {
        let blocks = parse_blocks("- one\n\n  still one\n- two");
        match &blocks[0] {
            MdBlock::List { loose, items, .. } => {
                assert!(*loose);
                assert_eq!(items.len(), 2);
            }
            other => panic!("expected list, got {other:?}"),
        }
    }

    #[test]
    fn paragraph_soft_wraps_to_width_and_keeps_emphasis() {
        let md = Markdown::new("the **quick** brown");
        let rows = md.lines(6);
        assert_eq!(rows.len(), 3);
        // "quick" stayed bold across the wrap boundary.
        let quick_row = &rows[1];
        assert!(
            quick_row
                .spans
                .iter()
                .any(|s| s.content.contains("quick")
                    && s.style.add_modifier.contains(Modifier::BOLD))
        );
    }

    #[test]
    fn blocks_are_separated_by_a_spacer_row() {
        // Heading, blank spacer, paragraph.
        assert_eq!(
            lines(Markdown::new("# H\n\nbody"), 4, 3),
            "H   \n    \nbody\n"
        );
    }

    #[test]
    fn scroll_skips_composed_rows() {
        let md = Markdown::new("a\n\nb\n\nc").scroll(2);
        // Rows: "a","", "b","", "c" → skip 2 → start at "b".
        assert_eq!(lines(md, 1, 1), "b\n");
    }

    #[test]
    fn block_frames_content_in_the_inner_area() {
        assert_eq!(
            lines(Markdown::new("hi").block(Block::bordered()), 4, 3),
            "┌──┐\n│hi│\n└──┘\n"
        );
    }

    #[test]
    fn zero_area_and_zero_width_are_no_ops() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        Markdown::new("# x").render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
        assert!(Markdown::new("# x").lines(0).is_empty());
    }

    // --- embedded diagrams (opt-in via `diagrams`) -------------------------

    #[test]
    fn diagram_lang_maps_only_the_diagram_info_strings() {
        assert_eq!(diagram_lang("mermaid"), Some(DiagramKind::Mermaid));
        assert_eq!(diagram_lang("MMD"), Some(DiagramKind::Mermaid));
        assert_eq!(diagram_lang("structurizr"), Some(DiagramKind::Structurizr));
        assert_eq!(diagram_lang("c4"), Some(DiagramKind::Structurizr));
        assert_eq!(diagram_lang("canvas"), Some(DiagramKind::JsonCanvas));
        assert_eq!(diagram_lang("jsoncanvas"), Some(DiagramKind::JsonCanvas));
        // A real programming language stays a code block.
        assert_eq!(diagram_lang("rust"), None);
        assert_eq!(diagram_lang(""), None);
    }

    #[test]
    fn diagrams_off_is_byte_identical_and_keeps_a_fence_as_code() {
        // Default: a ```mermaid fence is still verbatim code (the raw DSL
        // text and the dim language caption are present) — unchanged.
        let src = "```mermaid\ngraph TD\nA-->B\n```";
        let code = lines(Markdown::new(src), 24, 6);
        assert!(code.contains("graph TD"), "raw DSL shown as code:\n{code}");
        assert!(code.contains("mermaid"), "language caption:\n{code}");
        // `.diagrams(false)` is exactly the default; the opt-in is additive.
        assert_eq!(
            Markdown::new(src).lines(24),
            Markdown::new(src).diagrams(false).lines(24)
        );
        // A document with no diagram fence renders identically either way,
        // so turning the feature on cannot regress existing prose.
        let doc = "# Title\n\nSome **prose** and a list:\n\n- one\n- two\n\n\
                   ```rust\nfn main() {}\n```\n\n> a quote\n";
        assert_eq!(
            Markdown::new(doc).lines(40),
            Markdown::new(doc).diagrams(true).lines(40),
            "no diagram fence ⇒ `diagrams(true)` is a no-op"
        );
    }

    #[test]
    fn diagrams_on_renders_a_mermaid_fence_as_a_diagram() {
        let src = "```mermaid\ngraph TD\nA-->B\n```";
        let out = lines(Markdown::new(src).diagrams(true), 30, 16);
        // The nodes are drawn and connected by a real (top-down) arrow…
        assert!(out.contains('A') && out.contains('B'), "nodes:\n{out}");
        assert!(out.contains('▼'), "a rendered down-arrow:\n{out}");
        // …and the raw DSL header is no longer shown verbatim as code.
        assert!(!out.contains("graph TD"), "rendered, not code:\n{out}");
        // Deterministic — same source, same width, same pixels.
        assert_eq!(out, lines(Markdown::new(src).diagrams(true), 30, 16));
    }

    #[test]
    fn diagrams_on_renders_a_structurizr_c4_fence() {
        let src = "```structurizr\nworkspace \"S\" {\n model {\n \
                   u = person \"User\"\n s = softwareSystem \"Sys\"\n \
                   u -> s \"Uses\"\n }\n views {\n systemContext s {\n \
                   include *\n }\n }\n}\n```";
        let out = lines(Markdown::new(src).diagrams(true), 60, 20);
        assert!(out.contains("System Context"), "C4 view header:\n{out}");
        assert!(out.contains("User"), "the person element:\n{out}");
        assert!(
            !out.contains("workspace \"S\""),
            "rendered, not code:\n{out}"
        );
    }

    #[test]
    fn diagrams_on_leaves_a_non_diagram_fence_as_code() {
        // Only the diagram info strings are intercepted; ```rust is still a
        // syntax-highlighted, verbatim code block even with diagrams on.
        let src = "```rust\nfn main() {}\n```";
        let out = lines(Markdown::new(src).diagrams(true), 20, 2);
        assert!(out.contains("rust"), "language caption kept:\n{out}");
        assert!(out.contains("fn main() {}"), "code verbatim:\n{out}");
    }

    #[test]
    fn an_unparseable_embedded_diagram_degrades_not_panics() {
        // Hostile / empty bodies are the renderer's own placeholder, never a
        // panic, and always contribute at least one row.
        let bad = "intro\n\n```mermaid\n%%%% not a diagram\n```\n\nafter";
        let rows = Markdown::new(bad).diagrams(true).lines(40);
        assert!(!rows.is_empty());
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 4));
        Markdown::new("```structurizr\n\n```")
            .diagrams(true)
            .render(buf.area(), &mut buf);
        // A zero-width nested context still cannot panic.
        let mut tiny = Buffer::empty(Rect::new(0, 0, 2, 2));
        Markdown::new("```canvas\n{}\n```")
            .diagrams(true)
            .render(tiny.area(), &mut tiny);
    }

    #[test]
    fn a_diagram_cache_is_byte_identical_and_memoises_per_source_width() {
        // A doc with two embedded diagrams (Mermaid + Structurizr) — the
        // kitchen-sink Rich Text §10 shape.
        let doc = "intro\n\n```mermaid\ngraph TD\n A-->B\n B-->C\n```\n\n\
                   mid\n\n```structurizr\nworkspace \"S\" {\n model {\n \
                   u = person \"U\"\n s = softwareSystem \"X\"\n u -> s \"Uses\"\n }\n \
                   views {\n systemContext s {\n include *\n }\n }\n}\n```\n\nend";

        let uncached = Markdown::new(doc).diagrams(true).lines(50);

        // The contract: a hit and a miss produce byte-identical lines. The
        // cached widget's first `lines()` is all misses (computes), the
        // second is all hits — both must equal the no-cache path exactly.
        let cache = DiagramCache::new();
        let first = Markdown::new(doc)
            .diagrams(true)
            .diagram_cache(&cache)
            .lines(50);
        let second = Markdown::new(doc)
            .diagrams(true)
            .diagram_cache(&cache)
            .lines(50);
        assert_eq!(first, uncached, "cache miss is byte-identical to no cache");
        assert_eq!(second, uncached, "cache hit is byte-identical too");

        // Two diagrams memoised at this one width (not re-rasterised).
        assert_eq!(cache.len(), 2);

        // A different width is a distinct key (miss → recompute), still
        // byte-identical to a fresh uncached measure at that width.
        let narrow_uncached = Markdown::new(doc).diagrams(true).lines(28);
        let narrow_cached = Markdown::new(doc)
            .diagrams(true)
            .diagram_cache(&cache)
            .lines(28);
        assert_eq!(narrow_cached, narrow_uncached);
        assert_eq!(cache.len(), 4, "two diagrams × two widths");

        // A non-diagram fence is unaffected by the cache (still code).
        let code = "```rust\nfn main() {}\n```";
        assert_eq!(
            Markdown::new(code)
                .diagrams(true)
                .diagram_cache(&DiagramCache::new())
                .lines(20),
            Markdown::new(code).diagrams(true).lines(20),
        );
    }

    #[test]
    fn cached_viewport_borrows_rows_without_mutating_them() {
        let cache = MarkdownCache::new();
        let mut doc = String::from("# Title\n\nred **bold** text\n\nlast");
        let area = Rect::new(2, 1, 10, 3);
        assert_eq!(Markdown::new(doc.as_str()).cache(&cache).line_count(0), 0);
        assert!(cache.is_empty());
        for bg in [Color::Blue, Color::Green] {
            let md = Markdown::new(doc.as_str())
                .scroll(1)
                .style(Style::new().bg(bg));
            let mut expected = Buffer::empty(area);
            md.clone().render(area, &mut expected);
            let cached = md.cache(&cache);
            let original = cached.lines(area.width);
            assert_eq!(cached.line_count(area.width), original.len());
            let mut actual = Buffer::empty(area);
            cached.clone().render(area, &mut actual);
            assert_eq!(actual, expected);
            assert_eq!(cached.lines(area.width), original);
        }
        assert_eq!(cache.len(), 1, "style and scroll do not change layout");
        // Mutating a string in place must invalidate a previous source hit.
        doc.replace_range(2..7, "Other");
        let md = Markdown::new(doc.as_str());
        assert_eq!(md.clone().cache(&cache).lines(10), md.lines(10));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn a_markdown_cache_is_byte_identical_and_keys_on_every_input() {
        // A real document — headings, emphasis, a link, a list, code, a
        // quote — so the parse + layout is non-trivial (the ~1.5 ms path).
        let doc = "# Title\n\nA **bold** word, *italic*, and a \
                   [docs link](https://x) in prose that wraps.\n\n\
                   - one\n- two\n  - nested\n\n> a block quote\n\n\
                   ```rust\nfn main() { let x = 1; }\n```\n\nThe tail.";

        // The contract: a hit and a miss are byte-identical. First `lines()`
        // is the miss (computes on the unchanged path), the second is the
        // hit — both equal the no-cache output exactly.
        let uncached = Markdown::new(doc).lines(40);
        let cache = MarkdownCache::new();
        let miss = Markdown::new(doc).cache(&cache).lines(40);
        let hit = Markdown::new(doc).cache(&cache).lines(40);
        assert_eq!(miss, uncached, "cache miss == no cache");
        assert_eq!(hit, uncached, "cache hit == no cache");
        assert_eq!(cache.len(), 1, "parsed+laid-out once, reused");

        // Render byte-identical too (the strongest check — the
        // DiagramCache/ConversationCache discipline).
        let area = Rect::new(0, 0, 40, 24);
        let mut a = Buffer::empty(area);
        let mut b = Buffer::empty(area);
        Markdown::new(doc).render(area, &mut a);
        Markdown::new(doc).cache(&cache).render(area, &mut b);
        assert_eq!(a, b, "a cached render is byte-identical to an uncached one");

        // Every input `lines()` reads is part of the key — a change is a
        // miss that re-derives correctly (the real MD-1 focus/theme
        // wrinkle), never a stale hit:
        let focused = Markdown::new(doc).focused_link(0);
        assert_eq!(
            focused.clone().cache(&cache).lines(40),
            focused.lines(40),
            "focused_link is keyed (no stale link highlight)"
        );
        let th = MarkdownTheme {
            heading_colors: [Color::Red; 6],
            ..MarkdownTheme::default()
        };
        let themed = Markdown::new(doc).theme(th);
        assert_eq!(
            themed.clone().cache(&cache).lines(40),
            themed.lines(40),
            "theme is keyed"
        );
        // base(40) + focused(40) + themed(40) + the width below.
        let _ = Markdown::new(doc).cache(&cache).lines(72);
        assert_eq!(cache.len(), 4, "source/width/focus/theme all key");

        // No cache attached ⇒ exactly the pre-cache behaviour.
        assert_eq!(Markdown::new(doc).lines(40), uncached);
    }
}
