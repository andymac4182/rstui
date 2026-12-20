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
//! - Up to 48 nested list or quote levels and 48 inline levels. Deeper
//!   markers stay visible as text to bound stack use on streamed input.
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
mod fragments;
mod ink;
mod refs;
mod rich;
mod scan;
mod tokens;
pub use examples::{ExampleHit, ExampleMode, ExampleTabs, MarkdownExamples};
pub use extensions::{Callout, DocumentTask, Frontmatter};
mod outline;
use crate::block::Block;
use crate::diagram_cache::DiagramCache;
use crate::link::Link;
use crate::markdown_cache::{CachedMarkdown, MarkdownCache};
pub(crate) use document::LinkIndex;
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
    /// repeated draws. Streaming renders up to 2,048 UTF-8 bytes directly,
    /// including references, tables, lists, code and embedded diagrams.
    /// Long inputs and documents with an explicit diagram cache use the
    /// ordinary layout path. An explicit [`Self::cache`] takes precedence.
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
    /// inline into the document flow by the matching [`Mermaid`](crate::Mermaid) /
    /// [`Structurizr`](crate::Structurizr) / [`JsonCanvas`](crate::JsonCanvas) widget — instead of as a verbatim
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
    /// Rendering, [pointer queries](Self::with_link_at) and
    /// [measuring](Self::line_count) reuse cached rows by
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
            None => compact::layout(self, width, None)
                .or_else(|| rich::layout(self, width, None))
                .unwrap_or_else(|| self.layout_lines(width).len()),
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
        self.with_cache(width, |_, layout| layout.rows)
    }

    fn with_cache<R>(
        &self,
        width: u16,
        use_rows: impl FnOnce(&MarkdownCache, CachedMarkdown) -> R,
    ) -> Option<R> {
        if width == 0 {
            return None;
        }
        let scoped;
        let cache = match self.cache {
            Some(cache) => cache,
            None => {
                if self.streaming && (compact::supported(self) || rich::supports(self)) {
                    return None;
                }
                scoped = crate::RenderCache::resource::<MarkdownCache>()?;
                &scoped
            }
        };
        #[cfg(feature = "cache-stats")]
        let mut hit = true;
        let layout = cache.resolve(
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
                let mut targets = LinkIndex::default();
                let rows = self.layout(width, Some(&mut targets), None);
                (rows, targets)
            },
        );
        #[cfg(feature = "cache-stats")]
        if self.cache.is_none() {
            crate::RenderCache::record(|stats| &mut stats.markdown, hit);
        }
        Some(use_rows(cache, layout))
    }

    fn layout_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.layout(width, None, None)
    }

    fn layout(
        &self,
        width: u16,
        mut targets: Option<&mut LinkIndex>,
        mut navigation: Option<&mut Navigation>,
    ) -> Vec<Line<'static>> {
        if width == 0 {
            return Vec::new();
        }
        let (defs, src) = collect_defs(self.source.as_ref());
        let mut index = navigation
            .as_deref_mut()
            .map(|nav| document::SourceIndex::new(&self.source, nav));
        let mut discard = Vec::new();
        let links = targets
            .as_deref_mut()
            .map_or(&mut discard, |index| &mut index.registry);
        let blocks = blocks_indexed(
            &src,
            links,
            self.focused_link,
            &self.theme,
            &defs,
            index.as_mut(),
            0,
        );
        let mut rows = Vec::new();
        let mut context = LayoutContext {
            theme: &self.theme,
            diagrams: self.diagrams,
            cache: self.diagram_cache,
            targets,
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
        if let Some(index) = self.with_cache(inner.width, |_, layout| layout.targets) {
            return index.map_or_else(Vec::new, |index| {
                index.link_regions(inner, self.scroll).collect()
            });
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
        self.with_link_at(position, area, |index, _| index)
    }

    /// Resolve a pointer position and inspect its target without copying the
    /// URL or building an owned [activation](crate::link::LinkActivation).
    /// Calls `visit` exactly once for a hit and never for a miss. The
    /// destination is borrowed for the call, including resolved references.
    /// With [a cache](Self::cache), rendering and lookup share the layout
    /// at the current inner width. For a large document, [`MarkdownDocument::link_at`]
    /// also skips the source comparison that guards the cache key.
    ///
    /// ```
    /// use rstui_core::{Position, Rect};
    /// use rstui_widgets::Markdown;
    /// let text = Markdown::new("See [ticket](#42)");
    /// let ticket = text.with_link_at(Position::new(4, 0), Rect::new(0, 0, 40, 2),
    ///     |_, href| href.strip_prefix('#')?.parse::<u64>().ok());
    /// assert_eq!(ticket.flatten(), Some(42));
    /// ```
    pub fn with_link_at<T>(
        &self,
        position: Position,
        area: Rect,
        visit: impl FnOnce(usize, &str) -> T,
    ) -> Option<T> {
        let inner = self.inner(area);
        if !inner.contains(position) {
            return None;
        }
        if self.is_plain_row(inner.width) {
            return None;
        }
        if let Some(index) = self.with_cache(inner.width, |_, layout| layout.targets) {
            // No cache borrow crosses the user's callback. It can clear or
            // repopulate the cache without invalidating the borrowed href.
            let targets = index?;
            let index = targets.link_at(position, inner, self.scroll)?;
            return Some(visit(index, targets.registry[index].href.as_ref()));
        }
        if rich::supports(self) {
            let hit = rich::hit(self, position, inner)?;
            return Some(visit(hit.index, hit.href.as_str()));
        }
        let doc = self.prepare(inner.width);
        let index = doc.link_at(position, inner, self.scroll)?;
        Some(visit(index, doc.links()[index].href.as_ref()))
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
        self.with_link_at(position, area, |index, href| crate::link::LinkActivation {
            index,
            href: href.to_owned(),
        })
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
                .with_cache(inner.width, |cache, layout| {
                    cache
                        .window
                        .paint(&layout.rows, self.scroll, inner, buf, base)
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
                if rich::layout(&self, inner.width, Some((inner, buf))).is_some() {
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
    blocks_indexed(src, links, focused, theme, defs, None, 0)
}

// Keep a bounded stack even for arbitrarily many nested, streamed markers.
const MAX_NESTING: usize = 48;

fn blocks_indexed(
    src: &str,
    links: &mut Vec<Link<'static>>,
    focused: Option<usize>,
    theme: &MarkdownTheme,
    defs: &LinkDefs,
    mut index: Option<&mut document::SourceIndex<'_>>,
    depth: usize,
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
        let mut spans = |text: &str| inline(text, links, focused, theme, defs);
        let block = match scan::take(&lines, &mut i, depth) {
            scan::Part::Blank => continue,
            scan::Part::Rule => MdBlock::Rule,
            scan::Part::Heading(level, text) => MdBlock::Heading {
                level,
                spans: spans(text),
            },
            scan::Part::Paragraph(level, parts) => {
                let text = scan::join::<256>(parts, ' ', true);
                let spans = spans(&text);
                match level {
                    Some(level) => MdBlock::Heading { level, spans },
                    None => MdBlock::Paragraph(spans),
                }
            }
            scan::Part::Code {
                lang,
                lines,
                indented,
            } => MdBlock::Code {
                lang: lang.to_owned(),
                lines: lines
                    .iter()
                    .map(|&l| if indented { scan::indented_line(l) } else { l }.to_owned())
                    .collect(),
            },
            scan::Part::Footnote { label, head, more } => MdBlock::Footnote {
                key: normalize_ref(label),
                body: spans(&scan::footnote(label, head, more)),
            },
            scan::Part::Quote(chunk) => {
                let (note, quoted) = scan::quote(chunk);
                MdBlock::Quote(
                    note,
                    blocks_indexed(
                        &quoted.join("\n"),
                        links,
                        focused,
                        theme,
                        defs,
                        None,
                        depth + 1,
                    ),
                )
            }
            scan::Part::List(first) => {
                let (items, loose) = scan::list(&lines, &mut i, first);
                let items = items
                    .iter()
                    .map(|item| {
                        let body = item.body(&lines);
                        MdItem {
                            task: item.task,
                            blocks: blocks_indexed(
                                &body.join("\n"),
                                links,
                                focused,
                                theme,
                                defs,
                                None,
                                depth + 1,
                            ),
                        }
                    })
                    .collect();
                MdBlock::List {
                    ordered: first.ordered.is_some(),
                    start: first.ordered.unwrap_or(1),
                    items,
                    loose,
                }
            }
            scan::Part::Table(table) => {
                let aligns = scan::alignments(table[1]).expect("verified delimiter");
                let mut row = |line: &str| {
                    let mut out = Vec::with_capacity(aligns.len());
                    scan::cells(line, aligns.len(), |_, cell| out.push(spans(cell)));
                    out
                };
                let header = row(table[0]);
                let rows = table[2..].iter().map(|line| row(line)).collect();
                MdBlock::Table {
                    aligns: aligns.to_vec(),
                    header,
                    rows,
                }
            }
        };
        out.push(block);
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
#[cfg(test)]
fn parse_inline(text: &str) -> Vec<Span<'static>> {
    inline_spans_and_links(text, 0, None, &MarkdownTheme::default(), &LinkDefs::new())
        .0
        .spans
}

/// Returns the spans and links in reading order,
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
    let chars = refs::prepare(text, !defs.is_empty(), |key| {
        defs.get(key).map(String::as_str)
    });
    let mut toks = owned_tokens(&chars);
    let mut links = Vec::new();
    for t in &mut toks {
        if let InlineTok::Link {
            href,
            focused: is_focused,
            index,
            ..
        } = t
        {
            let i = base + links.len();
            *index = Some(i);
            *is_focused = focused == Some(i);
            links.push(Link::new("", std::mem::take(href)));
        }
    }
    let mut out = Inline::default();
    render_toks(&toks, Style::new(), theme, &mut out, 0);
    // Reuse the rendered ranges. Re-parsing every label here used to
    // rebuild a complete inner link registry for each level of nesting.
    let mut chars = out.spans.iter().flat_map(|span| span.content.chars());
    let mut current = 0;
    for link in &out.links {
        // take(0) would not advance the skip iterator.
        if link.cells.is_empty() {
            continue;
        }
        let text: String = chars
            .by_ref()
            .skip(link.cells.start - current)
            .take(link.cells.len())
            .collect();
        current = link.cells.end;
        links[link.index - base].label = Cow::Owned(text);
    }
    (out, links)
}

/// Document-scoped link reference definitions: a normalised label → its
/// destination. Resolved before inline parsing so `[text][label]` and friends
/// become ordinary inline links the existing lexer already handles.
type LinkDefs = std::collections::BTreeMap<String, String>;

/// CommonMark label matching is case-insensitive and whitespace-collapsed.
fn normalize_ref(label: &str) -> String {
    refs::normalized(label.chars()).as_str().to_owned()
}

fn collect_defs(src: &str) -> (LinkDefs, Cow<'_, str>) {
    if !src.contains('[') && !src.contains('\r') && extensions::frontmatter(src).is_none() {
        return (LinkDefs::new(), Cow::Borrowed(src));
    }
    let mut kept = Vec::new();
    let mut defs = LinkDefs::new();
    refs::collect(
        src,
        |line| kept.push(line),
        |label, dest| {
            defs.entry(label.as_str().to_owned())
                .or_insert_with(|| dest.as_str().to_owned());
        },
    );
    (defs, Cow::Owned(kept.join("\n")))
}

fn lex_inline(text: &str) -> Vec<InlineTok> {
    let chars: crate::inline_vec::InlineVec<_, 96> = text.chars().collect();
    owned_tokens(&chars)
}

fn owned_tokens(chars: &[char]) -> Vec<InlineTok> {
    use tokens::Token;
    let mut toks = Vec::new();
    tokens::lex(chars, |token| {
        toks.push(match token {
            Token::Lit(c) => InlineTok::Lit(c),
            Token::Delim(c) => InlineTok::Delim(c),
            Token::Code(text) => InlineTok::Code(text.iter().collect()),
            Token::Image(text) => InlineTok::Image {
                alt: text.iter().collect(),
            },
            Token::Link { label, dest, email } => InlineTok::Link {
                label: label.iter().collect(),
                href: tokens::href(dest, email).as_str().to_owned(),
                focused: false,
                index: None,
            },
        })
    });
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
fn render_toks(
    mut toks: &[InlineTok],
    base: Style,
    theme: &MarkdownTheme,
    out: &mut Inline,
    depth: usize,
) {
    if depth >= MAX_NESTING {
        return emit_literal(toks, base, theme, out, depth);
    }
    while let Some((open, need, close, delimiter)) = find_emph_tok(toks) {
        emit_literal(&toks[..open], base, theme, out, depth);
        let style = emphasis_style(theme, base, need, delimiter);
        render_toks(&toks[open + need..close], style, theme, out, depth + 1);
        toks = &toks[close + need..];
    }
    emit_literal(toks, base, theme, out, depth);
}

/// Emits a delimiter-free token slice as styled spans: literals (and inert
/// stray delimiters) become text under `base`; a code token is its own span.
fn emit_literal(
    toks: &[InlineTok],
    base: Style,
    theme: &MarkdownTheme,
    out: &mut Inline,
    depth: usize,
) {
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
                let start = out.len;
                render_label(label, link_style, theme, out, depth);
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
                render_label(alt, base.patch(theme.image), theme, out, depth);
            }
        }
    }
    if !buf.is_empty() {
        out.push(Span::styled(buf, base));
    }
}

fn render_label(text: &str, style: Style, theme: &MarkdownTheme, out: &mut Inline, depth: usize) {
    if depth < MAX_NESTING {
        render_toks(&lex_inline(text), style, theme, out, depth + 1);
    } else {
        out.push(Span::styled(text.to_owned(), style));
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
    targets: Option<&'a mut LinkIndex>,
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

/// Preserve the 512-row layout of embedded diagrams. Only rows
/// between the first and last non-whitespace glyph become lines.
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

/// Keep public, owned document lines identical to a full diagram render.
fn rasterise_diagram(source: &str, kind: DiagramKind, w: u16) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    ink::rows(source, kind, w, |cells| rows.push(Line::from_cells(cells)));
    rows
}

/// Tokens styled as keywords by the built-in code highlighter.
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

fn padding(pad: usize, align: Alignment) -> (usize, usize) {
    match align {
        Alignment::Left => (0, pad),
        Alignment::Right => (pad, 0),
        Alignment::Center => (pad / 2, pad - pad / 2),
    }
}

fn fit_widths(colw: &mut [usize], avail: usize) {
    let natural: usize = colw.iter().sum();
    if natural > avail {
        let sum = natural.max(1);
        for w in colw.iter_mut() {
            *w = (*w * avail / sum).max(1);
        }
        // Flooring can leave us a hair over; trim the widest deterministically.
        while colw.iter().sum::<usize>() > avail {
            let max = *colw.iter().max().unwrap();
            let i = colw.iter().position(|&w| w == max).unwrap();
            colw[i] -= 1;
        }
    }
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
    let (left, right) = padding(pad, align);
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
    fit_widths(&mut colw, avail);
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
            if let Some(targets) = context.targets.as_deref_mut() {
                targets.include(&cells[c], 0..colw[c], origin.1 + row, x + left);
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
                if let Some(targets) = context.targets.as_deref_mut() {
                    targets.include(source, range.clone(), origin.1 + out.len(), origin.0);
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
    fn empty_link_does_not_shift_later_labels() {
        let links = Markdown::new("pre []() [é中](a) [**hello**](b)").links();
        assert_eq!(links.len(), 3);
        assert_eq!(links[0].label, "");
        assert_eq!(links[1].label, "é中");
        assert_eq!(links[2].label, "hello");
    }

    #[test]
    fn nested_labels_are_bounded_and_keep_the_outer_target() {
        let deep = format!("{}visible{}", "[".repeat(2000), "](target)".repeat(2000));
        let links = Markdown::new(&deep).links();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].href, "target");
        assert!(links[0].label.contains("visible"));
        assert!(links[0].label.contains("]("));
        let quoted = format!("{}abc", "> ".repeat(2000));
        assert!(Markdown::new(&quoted).prepare(120).line_count() > 0);
    }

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
