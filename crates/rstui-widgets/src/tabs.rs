//! [`Tabs`] — a single horizontal row of titles with one highlighted, the
//! basis for top-level app sections, editor tab strips, and settings panes.
//!
//! # The same pure projection as [`List`](crate::List), one axis over
//!
//! [`List`](crate::List) made the case (see its module docs) that a selectable
//! widget in rstui is a *pure projection* of caller-owned state, never a
//! render-time mutator like ratatui's `StatefulWidget`: `App::view` takes
//! `&self`, so the selected index is ordinary application state the reducer
//! owns and changes in `update`. `Tabs` is the same pattern with the rows laid
//! out left-to-right instead of top-to-bottom — the
//! [`selected`](Tabs::selected) tab is read here, never written — which is the
//! concrete evidence that the projection model is axis-independent, not a
//! one-off that happened to fit a vertical list.
//!
//! The method and field are named [`selected`](Tabs::selected), identical to
//! [`List`](crate::List), on purpose: a developer composing both in one app
//! moves the same "which index is highlighted" idiom between them unchanged.
//!
//! By default the selected style affects title glyphs only. Choose
//! [`Tabs::segmented`] to highlight the padding and keep the selected
//! segment in view on narrow screens. [`Tabs::key`] and [`Tabs::tab_at`]
//! return original indices for the reducer to handle.

use std::borrow::Cow;

use crate::block::Block;
use rstui_core::{
    Buffer, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Line, Position, Rect, Span, Style,
    Widget,
};

/// Plain labels bypass Line construction and can refer to caller-owned
/// dynamic strings, including on the first frame.
#[derive(Debug, Clone)]
enum Titles<'a> {
    Lines(Cow<'a, [Line<'a>]>),
    Plain(&'a [&'a str]),
}

impl Titles<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Lines(lines) => lines.len(),
            Self::Plain(labels) => labels.len(),
        }
    }
    /// Tabs use one terminal cell per scalar, including in hit testing.
    /// Look at no more than the remaining width even for a huge title.
    fn cells(&self, i: usize, limit: usize) -> usize {
        let count = |text: &str, limit: usize| {
            let n = limit.min(text.len());
            if text.as_bytes()[..n].is_ascii() {
                n
            } else {
                text.chars().take(limit).count()
            }
        };
        match self {
            Self::Plain(labels) => count(labels[i], limit),
            Self::Lines(lines) => {
                let mut used = 0;
                for span in &lines[i].spans {
                    if used >= limit {
                        break;
                    }
                    used += count(&span.content, limit - used);
                }
                used
            }
        }
    }
}

/// A one-row strip of titles with at most one [`selected`](Self::selected).
///
/// Use [`Self::from_labels`] to borrow plain titles or [`Self::from_slice`]
/// for styled [`Line`]s. Titles render left to right as
/// `␣title␣` cells joined by a [`divider`](Self::divider) (default `│`), all
/// on the first row of the area (or of [`block.inner`](Block::inner) when a
/// framing [`block`](Self::block) is set), clipped at the right edge.
///
/// Styling cascades tabs → title-line → span (the same
/// [`Style::patch`](rstui_core::Style) model the text model uses); the base
/// [`style`](Self::style) also fills the strip row so a background spans it.
/// On the [`selected`](Self::selected) tab
/// [`highlight_style`](Self::highlight_style) is patched **last** over the
/// title glyphs. [`Self::segmented`] includes both pads. The divider always
/// keeps its own style. An out-of-range index selects nothing.
///
/// # Example
///
/// ```
/// use rstui_core::{Buffer, Position, Rect, Widget};
/// use rstui_widgets::Tabs;
///
/// let mut buf = Buffer::empty(Rect::new(0, 0, 13, 1));
/// Tabs::new(["One", "Two"]).selected(Some(1)).render(buf.area(), &mut buf);
///
/// // Rendered as ` One │ Two   `: a leading pad, a divider between tabs.
/// assert_eq!(buf.get(Position::new(1, 0)).unwrap().symbol, 'O');
/// assert_eq!(buf.get(Position::new(5, 0)).unwrap().symbol, '│');
/// assert_eq!(buf.get(Position::new(7, 0)).unwrap().symbol, 'T');
/// ```
#[derive(Debug, Clone)]
pub struct Tabs<'a> {
    titles: Titles<'a>,
    block: Option<Block<'a>>,
    style: Style,
    highlight_style: Style,
    divider: Span<'a>,
    selected: Option<usize>,
    segments: bool,
}

impl Default for Tabs<'_> {
    fn default() -> Self {
        Self {
            titles: Titles::Plain(&[]),
            block: None,
            style: Style::new(),
            highlight_style: Style::new(),
            divider: Span::raw("│"),
            selected: None,
            segments: false,
        }
    }
}

impl<'a> Tabs<'a> {
    /// A strip of `titles`, nothing selected, default `│` divider.
    pub fn new<I, T>(titles: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<Line<'a>>,
    {
        Self {
            titles: Titles::Lines(Cow::Owned(titles.into_iter().map(Into::into).collect())),
            ..Self::default()
        }
    }

    /// A strip over caller-owned `titles` the widget **borrows** instead of
    /// collecting a fresh `Vec` each frame — the allocation-free path for a
    /// reducer that already holds `&[Line]` in its model (the pure-projection
    /// seam). Identical projection to [`new`](Self::new); the existing
    /// owned-iterator constructor is unchanged (it just wraps the collected
    /// `Vec` in `Cow::Owned`), so this is purely additive.
    #[must_use]
    pub fn from_slice(titles: &'a [Line<'a>]) -> Self {
        Self {
            titles: Titles::Lines(Cow::Borrowed(titles)),
            ..Self::default()
        }
    }

    /// Borrow plain titles without building lines or collecting an iterator.
    #[must_use]
    pub fn from_labels(titles: &'a [&'a str]) -> Self {
        Self {
            titles: Titles::Plain(titles),
            ..Self::default()
        }
    }

    /// A segmented strip with borrowed text and no setup allocations.
    #[must_use]
    pub fn segmented_labels(titles: &'a [&'a str], selected: usize) -> Self {
        Self::from_labels(titles).segments(selected)
    }

    /// A compact segmented switch. Highlight the selected segment including
    /// its padding, and scroll the strip just enough to keep it visible.
    /// Overrides made later with [`Self::highlight_style`] take precedence.
    #[must_use]
    pub fn segmented(titles: &'a [Line<'a>], selected: usize) -> Self {
        Self::from_slice(titles).segments(selected)
    }
    fn segments(self, selected: usize) -> Self {
        Self {
            segments: true,
            selected: Some(selected),
            highlight_style: Style::new().add_modifier(rstui_core::Modifier::REVERSED),
            ..self
        }
    }
    /// Map an unmodified arrow, Home or End to the intended selection. The
    /// caller controls focus, activation and whether the transition is allowed.
    #[must_use]
    pub fn key(&self, event: KeyEvent) -> Option<usize> {
        if event.modifiers != KeyModifiers::NONE || event.kind == KeyEventKind::Release {
            return None;
        }
        let last = self.titles.len().checked_sub(1)?;
        let active = self.selected.filter(|i| *i <= last);
        match event.code {
            KeyCode::Left => Some(active.map_or(last, |i| i.saturating_sub(1))),
            KeyCode::Right => Some(active.map_or(0, |i| (i + 1).min(last))),
            KeyCode::Home => Some(0),
            KeyCode::End => Some(last),
            _ => None,
        }
    }
    fn first(&self, width: u16) -> usize {
        let Some(mut i) = self
            .selected
            .filter(|&i| self.segments && i < self.titles.len() && i > 0)
        else {
            return 0;
        };
        let width = usize::from(width);
        let divider = self.divider.content.chars().take(width).count();
        let mut left = width;
        let mut start = i;
        loop {
            let cells = self.titles.cells(i, left) + 2;
            if cells > left {
                break;
            }
            start = i;
            if i == 0 || cells + divider >= left {
                break;
            }
            left -= cells + divider;
            i -= 1;
        }
        start
    }

    /// Frames the strip in `block`; titles render into [`block.inner`](Block::inner).
    #[must_use]
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Sets the base [`Style`], beneath the tabs → title → span cascade. It
    /// also fills the strip row so a background spans the whole strip.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Sets the [`Style`] patched over the selected title's glyphs.
    ///
    /// Patched **last** in the cascade, so it overrides per-span styling, but
    /// applied to the title text only — the padding and dividers keep the
    /// base style (see the [module docs](self) for why).
    #[must_use]
    pub fn highlight_style(mut self, style: Style) -> Self {
        self.highlight_style = style;
        self
    }

    /// Sets the [`Span`] drawn between adjacent titles (never before the
    /// first or after the last). Defaults to `│`; carries its own style,
    /// patched over the base.
    #[must_use]
    pub fn divider(mut self, divider: impl Into<Span<'a>>) -> Self {
        self.divider = divider.into();
        self
    }

    /// Sets which title index is highlighted, or `None` for no selection.
    ///
    /// An index outside the title range simply highlights nothing — the
    /// caller owns the index (see the [module docs](self)).
    #[must_use]
    pub fn selected(mut self, selected: Option<usize>) -> Self {
        self.selected = selected;
        self
    }

    /// The title index at cell `pos` for `area`, if a tab is there.
    ///
    /// The pure inverse of the render walk — clicking the tab you see
    /// selects it, **including its variable width**: an even-split guess
    /// mis-hits (the kitchen-sink has a regression test for exactly that),
    /// so this advances title-by-title (` title ` plus the inter-tab
    /// [`divider`](Self::divider)) just as `render` stamps it, accounting
    /// for the framing [`block`](Self::block). The pads belong to their
    /// tab; a click on a divider or past the last tab is `None`. (Assumes
    /// one cell per title `char`, the norm — same basis as the render.)
    #[must_use]
    pub fn tab_at(&self, area: Rect, pos: Position) -> Option<usize> {
        let inner = match &self.block {
            Some(b) => b.inner(area),
            None => area,
        };
        if inner.is_empty() || pos.y != inner.top() {
            return None;
        }
        let right = inner.right();
        if pos.x < inner.left() || pos.x >= right {
            return None;
        }
        let div_w = self
            .divider
            .content
            .chars()
            .take(usize::from(inner.width))
            .count() as u16;
        let mut x = inner.left();
        let first = self.first(inner.width);
        for i in first..self.titles.len() {
            if i > first {
                x = x.saturating_add(div_w); // the divider belongs to no tab
            }
            let start = x;
            // `␣title␣`: a one-cell pad on each side of the title.
            let limit = usize::from(right.saturating_sub(x));
            let title_cells = self.titles.cells(i, limit);
            let w = (title_cells as u16).saturating_add(2);
            let end = start.saturating_add(w).min(right);
            if pos.x >= start && pos.x < end {
                return Some(i);
            }
            x = end;
            if x >= right {
                break;
            }
        }
        None
    }
}

impl Widget for Tabs<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let inner = self.block.as_ref().map_or(area, |block| block.inner(area));
        let first = self.first(inner.width);
        let Tabs {
            titles,
            block,
            style,
            highlight_style,
            divider,
            selected,
            segments,
        } = self;

        // The block (if any) frames the strip and reserves the inner area.
        if let Some(b) = block {
            b.render(area, buf);
        }
        if inner.is_empty() {
            return;
        }

        // The strip is one row; its base style fills that row so a background
        // spans the whole strip (padding and dividers included), with glyphs
        // layering the tabs → title → span cascade on top.
        let y = inner.top();
        buf.set_style(Rect::new(inner.left(), y, inner.width, 1), style);

        let right = inner.right();
        let divider_style = style.patch(divider.style);
        let mut pos = Position::new(inner.left(), y);
        for i in first..titles.len() {
            if i > first {
                pos = buf.set_str_clipped(pos, right - pos.x, &divider.content, divider_style);
            }
            if pos.x >= right {
                break;
            }
            let is_selected = selected == Some(i);
            let pad = if segments && is_selected {
                style.patch(highlight_style)
            } else {
                style
            };
            buf.set_cell(pos, ' ', pad);
            pos.x += 1;
            let highlighted = |s: Style| {
                if is_selected {
                    s.patch(highlight_style)
                } else {
                    s
                }
            };
            match &titles {
                Titles::Plain(labels) => {
                    pos = buf.set_str_clipped(pos, right - pos.x, labels[i], highlighted(style));
                }
                Titles::Lines(lines) => {
                    let base = style.patch(lines[i].style);
                    for span in &lines[i].spans {
                        if pos.x >= right {
                            break;
                        }
                        pos = buf.set_str_clipped(
                            pos,
                            right - pos.x,
                            &span.content,
                            highlighted(base.patch(span.style)),
                        );
                    }
                }
            }
            if pos.x >= right {
                break;
            }
            buf.set_cell(pos, ' ', pad);
            pos.x += 1;
            if pos.x >= right {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Color, Modifier};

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
    fn titles_are_space_padded_and_divider_joined() {
        assert_eq!(lines(Tabs::new(["A", "B", "C"]), 13, 1), " A │ B │ C   \n");
    }

    #[test]
    fn no_divider_before_the_first_or_after_the_last_tab() {
        // One tab: just ` X `, no divider at all.
        assert_eq!(lines(Tabs::new(["X"]), 5, 1), " X   \n");
    }

    #[test]
    fn selected_highlights_only_the_title_glyphs() {
        let tabs = Tabs::new(["A", "B"])
            .selected(Some(1))
            .highlight_style(Style::new().bg(Color::Blue));
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        tabs.render(buf.area(), &mut buf);
        // ` A │ B  ` — only the 'B' glyph at x=5 carries the highlight; the
        // divider, padding, and the unselected 'A' keep the base style.
        assert_eq!(buf.get(Position::new(5, 0)).unwrap().symbol, 'B');
        assert_eq!(buf.get(Position::new(5, 0)).unwrap().bg, Color::Blue);
        for x in [1, 3, 4, 6] {
            assert_eq!(buf.get(Position::new(x, 0)).unwrap().bg, Color::Reset);
        }
    }

    #[test]
    fn no_selection_highlights_nothing() {
        let tabs = Tabs::new(["A", "B"]).highlight_style(Style::new().bg(Color::Blue));
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        tabs.render(buf.area(), &mut buf);
        for x in 0..8 {
            assert_eq!(buf.get(Position::new(x, 0)).unwrap().bg, Color::Reset);
        }
    }

    #[test]
    fn a_selection_out_of_range_highlights_nothing() {
        let tabs = Tabs::new(["A", "B"])
            .selected(Some(7))
            .highlight_style(Style::new().bg(Color::Blue));
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        tabs.render(buf.area(), &mut buf);
        for x in 0..8 {
            assert_eq!(buf.get(Position::new(x, 0)).unwrap().bg, Color::Reset);
        }
    }

    #[test]
    fn a_custom_divider_replaces_the_default() {
        assert_eq!(
            lines(Tabs::new(["A", "B"]).divider("--"), 9, 1),
            " A -- B  \n"
        );
    }

    #[test]
    fn the_strip_clips_at_the_right_edge_without_panicking() {
        // Width 6 cuts through the second tab: ` A │ B  ` clipped to ` A │ B`.
        assert_eq!(lines(Tabs::new(["A", "B", "C"]), 6, 1), " A │ B\n");
    }

    #[test]
    fn block_frames_the_strip_in_the_inner_area() {
        assert_eq!(
            lines(Tabs::new(["A", "B"]).block(Block::bordered()), 9, 3),
            "┌───────┐\n│ A │ B │\n└───────┘\n"
        );
    }

    #[test]
    fn a_block_too_small_for_an_inner_area_draws_no_titles() {
        assert_eq!(
            lines(Tabs::new(["A"]).block(Block::bordered()), 2, 2),
            "┌┐\n└┘\n"
        );
    }

    #[test]
    fn base_style_fills_the_whole_strip_row() {
        let tabs = Tabs::new(["A", "B"]).style(Style::new().bg(Color::Red));
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        tabs.render(buf.area(), &mut buf);
        // Padding, dividers, and the trailing slack all share the base bg.
        for x in 0..8 {
            assert_eq!(buf.get(Position::new(x, 0)).unwrap().bg, Color::Red);
        }
    }

    #[test]
    fn style_cascades_tabs_title_span_and_highlight_wins_last() {
        // Title line is BOLD; one span is red. The tabs base is green. On the
        // selected tab the highlight bg is patched last over the glyphs.
        let title = Line::from(vec![
            Span::styled("X", Style::new().fg(Color::Red)),
            Span::raw("y"),
        ])
        .style(Style::new().add_modifier(Modifier::BOLD));
        let tabs = Tabs::new([title])
            .style(Style::new().fg(Color::Green))
            .selected(Some(0))
            .highlight_style(Style::new().bg(Color::Blue));
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        tabs.render(buf.area(), &mut buf);

        // x=0 is the leading pad (base only); the title is at x=1,2.
        let cx = buf.get(Position::new(1, 0)).unwrap();
        assert_eq!(cx.symbol, 'X');
        assert_eq!(cx.fg, Color::Red); // span fg survives
        assert_eq!(cx.bg, Color::Blue); // highlight patched last
        assert!(cx.modifier.contains(Modifier::BOLD)); // line modifier cascades

        let cy = buf.get(Position::new(2, 0)).unwrap();
        assert_eq!(cy.symbol, 'y');
        assert_eq!(cy.fg, Color::Green); // inherits tabs base (no span fg)
        assert_eq!(cy.bg, Color::Blue);
        assert!(cy.modifier.contains(Modifier::BOLD));

        // The leading pad is base style only — no highlight bleed.
        let pad = buf.get(Position::new(0, 0)).unwrap();
        assert_eq!(pad.fg, Color::Green);
        assert_eq!(pad.bg, Color::Reset);
    }

    #[test]
    fn an_empty_strip_with_a_block_still_renders_the_block() {
        assert_eq!(
            lines(Tabs::new(Vec::<&str>::new()).block(Block::bordered()), 3, 3),
            "┌─┐\n│ │\n└─┘\n"
        );
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        Tabs::new(["hello"])
            .selected(Some(0))
            .render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }

    #[test]
    fn from_slice_renders_identically_to_the_owned_constructor() {
        // The borrowed constructor must be a byte-identical projection of
        // the same titles — `Cow::Borrowed` vs `Cow::Owned` is invisible to
        // render. Pinned with a selection so the highlight path is covered.
        let titles = [Line::raw("One"), Line::raw("Two"), Line::raw("Three")];
        let area = Rect::new(0, 0, 20, 1);
        let mut owned = Buffer::empty(area);
        Tabs::new(titles.iter().cloned())
            .selected(Some(1))
            .render(area, &mut owned);
        let mut borrowed = Buffer::empty(area);
        Tabs::from_slice(&titles)
            .selected(Some(1))
            .render(area, &mut borrowed);
        assert_eq!(owned.cells(), borrowed.cells());
    }

    #[test]
    fn tab_at_hits_variable_width_tabs_not_an_even_split() {
        // ` One ` = [0,5), `│` divider at 5, ` Two ` = [6,11), `│` at 11,
        // ` Three ` = [12,19).
        let t = Tabs::new(["One", "Two", "Three"]);
        let area = Rect::new(0, 0, 30, 1);
        assert_eq!(t.tab_at(area, Position::new(0, 0)), Some(0));
        assert_eq!(t.tab_at(area, Position::new(4, 0)), Some(0));
        assert_eq!(t.tab_at(area, Position::new(5, 0)), None); // the divider
        assert_eq!(t.tab_at(area, Position::new(6, 0)), Some(1));
        assert_eq!(t.tab_at(area, Position::new(10, 0)), Some(1));
        assert_eq!(t.tab_at(area, Position::new(12, 0)), Some(2));
        assert_eq!(t.tab_at(area, Position::new(18, 0)), Some(2));
        assert_eq!(t.tab_at(area, Position::new(25, 0)), None); // past the last
        assert_eq!(t.tab_at(area, Position::new(2, 1)), None); // not the strip row
        // A framing block insets the strip by its border.
        let b = Tabs::new(["A", "B"]).block(crate::Block::bordered());
        let ba = Rect::new(0, 0, 20, 3);
        assert_eq!(b.tab_at(ba, Position::new(2, 1)), Some(0)); // inner row
        assert_eq!(b.tab_at(ba, Position::new(2, 0)), None); // on the border
    }

    #[test]
    fn plain_and_styled_strips_agree_on_look_and_targets() {
        let labels = ["", "Work", "♒", "News", "äö", "Release candidates", " "];
        let lines = labels.map(Line::raw);
        for width in 0..41 {
            let area = Rect::new(5, 4, width, 3);
            for selected in 0..=labels.len() {
                for segmented in [false, true] {
                    let (plain, styled) = if segmented {
                        (
                            Tabs::segmented_labels(&labels, selected),
                            Tabs::segmented(&lines, selected),
                        )
                    } else {
                        (
                            Tabs::from_labels(&labels).selected(Some(selected)),
                            Tabs::from_slice(&lines).selected(Some(selected)),
                        )
                    };
                    let plain = plain
                        .divider(" + ")
                        .highlight_style(Style::new().bg(Color::Red))
                        .block(Block::bordered());
                    let styled = styled
                        .divider(" + ")
                        .highlight_style(Style::new().bg(Color::Red))
                        .block(Block::bordered());
                    let mut a = Buffer::empty(area);
                    let mut b = Buffer::empty(area);
                    for x in area.left()..area.right() {
                        let pos = Position::new(x, 5);
                        assert_eq!(plain.tab_at(area, pos), styled.tab_at(area, pos));
                    }
                    plain.render(area, &mut a);
                    styled.render(area, &mut b);
                    assert_eq!(a, b);
                }
            }
        }
    }
}
