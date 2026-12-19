//! Prepared, indexed message history. Owns the messages and their laid-out
//! rows together so a stale index can never be paired with a new slice.
//!
//! ```
//! use rstui_ai::{Transcript, UiMessage};
//! use rstui_core::{Buffer, Rect, ScrollState, Widget};
//! let mut history = Transcript::new(Vec::new(), 100);
//! let mut scroll = ScrollState::new();
//! history.push(UiMessage::default(), &mut scroll, 20);
//! let mut buf = Buffer::empty(Rect::new(0, 0, 100, 20));
//! history.view(&scroll).render(buf.area(), &mut buf);
//! ```

use crate::{
    Conversation, UiMessage,
    message::{Message, with_body},
};
use rstui_core::{Buffer, Line, Rect, ScrollState, Style, VirtualAxis};
use rstui_widgets::Markdown;

type Rows = Vec<Line<'static>>;

/// Live transcript with logarithmic scroll lookup and point updates.
/// Each prepared turn retains its formatted Markdown rows until an edit,
/// a width change or eviction. Use [`Self::trim_front`] to bound history.
/// Keep this in the model and call [`Self::view`] from the app's view.
#[derive(Debug, Clone)]
pub struct Transcript {
    width: u16,
    messages: Vec<UiMessage>,
    rows: Vec<Rows>,
    axis: VirtualAxis,
}

fn layout(message: &UiMessage, width: u16) -> Rows {
    if width == 0 {
        Vec::new()
    } else {
        with_body(message, |body| Markdown::new(body).lines(width))
    }
}

fn index(rows: &[Rows]) -> VirtualAxis {
    VirtualAxis::measured(rows.iter().map(|r| r.len() + 1))
        .gap(usize::from(crate::conversation::TURN_GAP))
}

impl Transcript {
    /// Prepare an initial history once at the content width.
    #[must_use]
    pub fn new(messages: Vec<UiMessage>, width: u16) -> Self {
        let rows: Vec<_> = messages.iter().map(|m| layout(m, width)).collect();
        let axis = index(&rows);
        Self {
            width,
            messages,
            rows,
            axis,
        }
    }
    /// Current source, in display order.
    #[must_use]
    pub fn messages(&self) -> &[UiMessage] {
        &self.messages
    }
    /// Borrow a single prepared turn with its role header. This works
    /// for the last turn and for messages without stable IDs. At any
    /// other width the widget falls back to measuring and wrapping the
    /// current contents. Call [`Self::resize`] before drawing to retain
    /// the allocation-free path.
    #[must_use]
    pub fn message(&self, index: usize) -> Option<Message<'_>> {
        Some(Message::new(self.messages.get(index)?).prepared(self.width, &self.rows[index]))
    }
    /// Prepared content width.
    #[must_use]
    pub fn width(&self) -> u16 {
        self.width
    }
    /// Per-turn geometry for hit testing and jumps.
    #[must_use]
    pub fn axis(&self) -> &VirtualAxis {
        &self.axis
    }
    /// Number of scrollable rows, including gaps and role lines.
    #[must_use]
    pub fn content_len(&self) -> usize {
        self.axis.total()
    }
    /// Project this exact history. An unexpected width falls back to the
    /// ordinary renderer until [`Self::resize`] prepares the new geometry.
    #[must_use]
    pub fn view<'a>(&'a self, scroll: &'a ScrollState) -> Conversation<'a> {
        Conversation::indexed(self, scroll)
    }
    /// Reflow at a new width. Preserve the first visible turn or tail intent.
    pub fn resize(&mut self, width: u16, scroll: &mut ScrollState, extent: usize) {
        if width == self.width {
            scroll.on_content_change(self.content_len(), extent);
            return;
        }
        let anchor = self.axis.anchor(scroll, extent, |i| i);
        self.width = width;
        for (rows, message) in self.rows.iter_mut().zip(&self.messages) {
            *rows = layout(message, width);
        }
        self.axis = index(&self.rows);
        self.axis.restore(scroll, extent, &anchor, |&i| Some(i));
    }
    /// Append one message, measuring only that message.
    pub fn push(&mut self, message: UiMessage, scroll: &mut ScrollState, extent: usize) {
        let rows = layout(&message, self.width);
        self.axis.push(rows.len() + 1);
        self.messages.push(message);
        self.rows.push(rows);
        scroll.on_content_change(self.content_len(), extent);
    }
    /// Replace one turn after an edit or streaming update and patch its height.
    /// Returns the old message, or `None` for an invalid index.
    pub fn replace(
        &mut self,
        at: usize,
        message: UiMessage,
        scroll: &mut ScrollState,
        extent: usize,
    ) -> Option<UiMessage> {
        if at >= self.messages.len() {
            return None;
        }
        let anchor = self.axis.anchor(scroll, extent, |i| i);
        let rows = layout(&message, self.width);
        self.axis.measure(at, rows.len() + 1);
        self.rows[at] = rows;
        let old = std::mem::replace(&mut self.messages[at], message);
        self.axis.restore(scroll, extent, &anchor, |&i| Some(i));
        Some(old)
    }
    /// Prepend a page. Existing lines move without reparsing. Rebuilding the
    /// prefix index is linear in the number of retained turns.
    pub fn prepend(&mut self, mut older: Vec<UiMessage>, scroll: &mut ScrollState, extent: usize) {
        if older.is_empty() {
            return;
        }
        let anchor = self.axis.anchor(scroll, extent, |i| i);
        let count = older.len();
        let mut rows = Vec::with_capacity(count + self.rows.len());
        rows.extend(older.iter().map(|m| layout(m, self.width)));
        rows.append(&mut self.rows);
        older.append(&mut self.messages);
        self.messages = older;
        self.rows = rows;
        self.axis = index(&self.rows);
        self.axis
            .restore(scroll, extent, &anchor, |&i| Some(i + count));
    }
    /// Drop the oldest turns. If the reader's turn was evicted, start
    /// at the oldest surviving turn. A tail follower stays pinned.
    pub fn trim_front(&mut self, count: usize, scroll: &mut ScrollState, extent: usize) {
        let n = count.min(self.messages.len());
        if n == 0 {
            return;
        }
        let anchor = self.axis.anchor(scroll, extent, |i| i);
        self.messages.drain(..n);
        self.rows.drain(..n);
        self.axis = index(&self.rows);
        if matches!(anchor,rstui_core::ViewAnchor::Item{index,..} if index<n) {
            scroll.scroll_to_top()
        } else {
            self.axis
                .restore(scroll, extent, &anchor, |&i| i.checked_sub(n));
        }
    }

    pub(crate) fn render_visible(&self, offset: usize, area: Rect, buf: &mut Buffer, style: Style) {
        for turn in self
            .axis
            .visible(offset, usize::from(area.bottom() - area.y))
        {
            let top = area.top() + turn.offset as u16;
            let mut body_y = top;
            if turn.skipped == 0 {
                Message::new(&self.messages[turn.index]).draw_role(
                    style,
                    Rect::new(area.x, top, area.width, 1),
                    buf,
                );
                body_y += 1;
            }
            let rows = self.rows[turn.index]
                .iter()
                .skip(turn.skipped.saturating_sub(1));
            for (y, line) in (body_y..top + turn.visible as u16).zip(rows) {
                // Conversation already filled the base style across the viewport.
                line.render_with_style(Rect::new(area.x, y, area.width, 1), buf, Style::new());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Role, StreamState, UiPart};
    use rstui_core::{Cell, Color, Modifier, Position, Widget};

    fn turn(text: &str) -> UiMessage {
        UiMessage {
            id: "duplicate".into(),
            role: Role::Assistant,
            parts: vec![UiPart::Text {
                text: text.into(),
                state: StreamState::Done,
            }],
            metadata: None,
        }
    }

    fn compare(history: &Transcript, scroll: &ScrollState, area: Rect) {
        let mut a = Buffer::filled(area, Cell::new('~'));
        let mut b = a.clone();
        let style = Style::new().bg(Color::Red).add_modifier(Modifier::ITALIC);
        let reference = Conversation::new(history.messages(), scroll).style(style);
        let view = history.view(scroll).style(style);
        assert_eq!(
            view.content_len(area.width),
            reference.content_len(area.width)
        );
        reference.render(area, &mut a);
        view.render(area, &mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn every_partial_turn_matches_fresh_layout_across_resizes_and_edits() {
        let mut t = Transcript::new(
            vec![
                turn("**Hello**\n\n- One\n- Two"),
                turn(""),
                turn("third **sample**"),
            ],
            10,
        );
        let mut sc = ScrollState::default();
        for width in [10, 11, 3, 40, 0] {
            let area = Rect::new(4, 2, width, 4);
            compare(&t, &sc, area);
            t.resize(width, &mut sc, 4);
            for off in 0..t.content_len() + 3 {
                sc.set_offset(off);
                compare(&t, &sc, area);
            }
        }
        t.resize(18, &mut sc, 4);
        // Leave enough content below the anchor for a full viewport.
        t.push(turn("tail"), &mut sc, 4);
        sc.set_offset(t.axis().start(1).unwrap() + 1);
        t.prepend(vec![turn("history"), turn("more")], &mut sc, 4);
        assert_eq!(sc.offset(), t.axis().start(3).unwrap() + 1);
        t.replace(0, turn("a\n\nb\n\nc"), &mut sc, 4);
        assert_eq!(sc.offset(), t.axis().start(3).unwrap() + 1);
        t.trim_front(2, &mut sc, 4);
        assert_eq!(sc.offset(), t.axis().start(1).unwrap() + 1);
        t.trim_front(2, &mut sc, 4);
        assert_eq!(sc.offset(), 0);
        compare(&t, &sc, Rect::new(1, 1, 18, 4));
    }

    #[test]
    fn jumping_and_following_survive_more_than_u16_rows() {
        let mut t = Transcript::new(vec![turn("x"); 22_000], 50);
        let mut sc = ScrollState::new();
        let area = Rect::new(0, 0, 50, 5);
        t.push(turn("final"), &mut sc, 5);
        assert_eq!(t.content_len(), 66002);
        assert_eq!(t.view(&sc).content_rows(50), u16::MAX);
        assert_eq!(sc.offset(), 65997);
        let mut buf = Buffer::empty(area);
        t.view(&sc).render(area, &mut buf);
        assert_eq!(buf.get(Position::new(0, 4)).unwrap().symbol, 'f');
        sc.set_offset(65535);
        assert!(!t.view(&sc).is_at_bottom(area));
        assert!(!Conversation::new(t.messages(), &sc).is_at_bottom(area));
        t.push(turn("arrived"), &mut sc, 5);
        assert_eq!(sc.offset(), 65535);
    }

    #[test]
    fn single_turn_view_handles_idless_last_messages_and_fallback_widths() {
        let mut msg = turn("**before**\n\n- short\n- after\n\n`sample`");
        msg.id.clear();
        let mut history = Transcript::new(vec![turn("one"), msg], 20);
        assert!(history.message(2).is_none());
        let mut sc = ScrollState::new();
        for edit in [false, true] {
            if edit {
                history.replace(1, turn("a different **value**\n\n次の行"), &mut sc, 3);
            }
            for width in [20, 12, 1, 0, 35] {
                for scroll in [0, 1, 2, 5, usize::MAX] {
                    let area = Rect::new(4, 5, width, 4);
                    let mut prepared = Buffer::filled(area, Cell::new('~'));
                    let mut fresh = prepared.clone();
                    let style = Style::new()
                        .fg(Color::Green)
                        .bg(Color::Red)
                        .add_modifier(Modifier::ITALIC);
                    let a = history.message(1).unwrap().style(style).scroll_rows(scroll);
                    let b = Message::new(&history.messages()[1])
                        .style(style)
                        .scroll_rows(scroll);
                    assert_eq!(a.row_count(width), b.row_count(width));
                    assert_eq!(a.height(width), b.height(width));
                    a.render(area, &mut prepared);
                    b.render(area, &mut fresh);
                    assert_eq!(prepared, fresh);
                }
            }
        }
    }

    #[test]
    fn single_turn_longer_than_terminal_coordinates_in_every_cache_mode() {
        use crate::ConversationCache;
        let message = turn(&format!("```\n{}last\n```", "a\n".repeat(65540)));
        let mut history = Transcript::new(vec![message, turn("after")], 23);
        let n = history.message(0).unwrap().row_count(23);
        assert!(n > 65_535);
        let first = &history.messages()[0];
        let mut sc = ScrollState::new();
        let area = Rect::new(0, 0, 23, 6);
        sc.set_offset(n - 4);
        let mut reference = Buffer::empty(area);
        history.view(&sc).render(area, &mut reference);
        assert_eq!(history.message(0).unwrap().height(23), u16::MAX);
        let mut cache = ConversationCache::default();
        for mode in 0..3 {
            if mode == 1 {
                cache.sync(history.messages(), 23);
            }
            if mode == 2 {
                cache.sync_rows(history.messages(), 23);
            }
            let view = Conversation::new(history.messages(), &sc).cache(&cache);
            assert_eq!(view.content_len(23), history.content_len());
            if mode != 0 {
                assert_eq!(cache.row_count(first, 23), Some(n));
                assert_eq!(cache.height(first, 23), Some(u16::MAX));
            }
            let mut actual = Buffer::empty(area);
            view.render(area, &mut actual);
            assert_eq!(reference, actual);
        }
        let mut actual = Buffer::empty(area);
        history
            .message(0)
            .unwrap()
            .scroll_rows(n - 5)
            .render(area, &mut actual);
        for y in 0..4 {
            for x in 0..23 {
                assert_eq!(
                    actual.get(Position::new(x, y + 1)),
                    reference.get(Position::new(x, y))
                );
            }
        }
        history.replace(0, turn("first"), &mut sc, 6);
        assert_eq!(history.message(0).unwrap().row_count(23), 2);
    }
}
