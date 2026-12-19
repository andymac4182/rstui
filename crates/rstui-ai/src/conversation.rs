//! [`Conversation`] — an auto-stick-to-bottom transcript, the rstui
//! translation of the ai-elements `Conversation` /
//! `ConversationContent` / `ConversationScrollButton` /
//! `messagesToMarkdown` family (`conversation.tsx`).
//!
//! # A pure projection of `&[UiMessage]` + a caller-owned [`ScrollState`]
//!
//! ai-elements wraps the transcript in `use-stick-to-bottom`: the view
//! stays pinned to the newest message while streaming, until the user
//! scrolls up. In rstui that "sticky-bottom intent" is exactly
//! [`rstui_core::ScrollState`] — a caller-owned value the **reducer**
//! drives in `update` (call
//! [`ScrollState::on_content_change`](rstui_core::ScrollState::on_content_change)
//! when a message/chunk arrives for sticky-bottom-while-streaming;
//! [`ScrollState::scroll_by`](rstui_core::ScrollState::scroll_by) for
//! wheel/keys; [`ScrollState::scroll_to_end`](rstui_core::ScrollState::scroll_to_end)
//! for the "jump to bottom" affordance). The widget only *reads*
//! [`ScrollState::offset`](rstui_core::ScrollState::offset) (ADR 0012 §P0)
//! — it never scrolls itself, exactly as `List`/`ScrollView` project a
//! caller-owned offset.
//!
//! # Row-indexed scrolling + caller-side windowing
//!
//! The transcript is flattened to **rows** (each [`Message`]'s
//! [`height`](Message::height) at the content width, plus a 1-row gap
//! between turns — the ai-elements `gap-8`). The offset is a row index;
//! [`Conversation`] renders **only the messages that intersect the
//! visible window** (it skips turns entirely above/below it) — the
//! pure-projection answer to virtualization
//! ([`docs/composition.md`](https://github.com/andymac4182/rstui/blob/main/docs/composition.md)
//! "build only the visible item range"). A 10 000-message transcript
//! costs one [`Markdown`](rstui_widgets::Markdown) layout per *visible*
//! turn, not per turn.
//!
//! # Affordances, as state not callbacks
//!
//! [`Conversation::is_at_bottom`] (ai-elements `isAtBottom`, gating the
//! scroll-to-bottom button) and [`Conversation::content_rows`] are pure
//! accessors; the "scroll to bottom" action is just the reducer calling
//! [`ScrollState::scroll_to_end`](rstui_core::ScrollState::scroll_to_end)
//! (no callback — ADR 0012 §P1). [`messages_to_markdown`] is the
//! ai-elements export verbatim (for copy / download).
//!
//! # Total, never a panic
//!
//! An empty area, a zero-size area, an empty transcript, an offset past
//! the end, and a turn taller than the viewport are all safe
//! clips/no-ops (the [`Gauge`](rstui_widgets::Gauge) totality rule).

use rstui_core::scroll::ScrollState;
use rstui_core::{Buffer, Color, Rect, Style, Widget};

use crate::conversation_cache::ConversationCache;
use crate::message::{Message, message_body_markdown, role_label};
use crate::model::UiMessage;

/// The ai-elements `defaultFormatMessage`: `**Role:** body-text` for one
/// turn (the body is its concatenated text/part markdown).
#[must_use]
pub fn format_message(message: &UiMessage) -> String {
    format!(
        "**{}:** {}",
        role_label(message.role),
        message_body_markdown(message)
    )
}

/// The ai-elements `messagesToMarkdown` export: every turn formatted by
/// [`format_message`], blank-line separated — for the copy / download
/// affordance. A pure function of the borrowed slice.
#[must_use]
pub fn messages_to_markdown(messages: &[UiMessage]) -> String {
    messages
        .iter()
        .map(format_message)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// One row between consecutive turns (the ai-elements `gap-8`).
pub(crate) const TURN_GAP: u16 = 1;

/// An auto-stick-to-bottom transcript of `&[UiMessage]`, a pure
/// projection of the slice plus a caller-owned [`ScrollState`] (`row`
/// offset).
///
/// # Example
///
/// ```
/// use rstui_core::scroll::ScrollState;
/// use rstui_core::{Buffer, Rect, Widget};
/// use rstui_ai::conversation::Conversation;
/// use rstui_ai::model::UiMessage;
/// use serde_json::json;
///
/// let msgs = vec![UiMessage::from_value(&json!({
///     "role": "user", "parts": [{ "type": "text", "text": "hi" }]
/// }))];
/// // `scroll` is caller-owned model state the reducer drives in `update`.
/// let scroll = ScrollState::new();
/// let mut buf = Buffer::empty(Rect::new(0, 0, 20, 6));
/// Conversation::new(&msgs, &scroll).render(buf.area(), &mut buf);
/// ```
#[derive(Debug, Clone)]
pub struct Conversation<'a> {
    messages: &'a [UiMessage],
    scroll: &'a ScrollState,
    style: Style,
    empty_text: &'a str,
    cache: Option<&'a ConversationCache>,
    history: Option<&'a crate::Transcript>,
}

impl<'a> Conversation<'a> {
    /// A transcript projecting `messages` at `scroll`'s offset, unstyled,
    /// with the ai-elements default empty-state text.
    #[must_use]
    pub fn new(messages: &'a [UiMessage], scroll: &'a ScrollState) -> Self {
        Self {
            messages,
            scroll,
            style: Style::new(),
            empty_text: "No messages yet",
            cache: None,
            history: None,
        }
    }

    pub(crate) fn indexed(history: &'a crate::Transcript, scroll: &'a ScrollState) -> Self {
        Self {
            history: Some(history),
            ..Self::new(history.messages(), scroll)
        }
    }

    /// Sets the base [`Style`] (also fills the transcript region).
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Sets the centred empty-state text shown when there are no messages
    /// (the ai-elements `ConversationEmptyState`).
    #[must_use]
    pub fn empty_text(mut self, empty_text: &'a str) -> Self {
        self.empty_text = empty_text;
        self
    }

    /// Reads the completed-turn heights held by [`ConversationCache`].
    /// Use [`ConversationCache::sync_rows`] in the reducer to also
    /// reuse their formatted Markdown rows as the viewport scrolls.
    #[must_use]
    pub fn cache(mut self, cache: &'a ConversationCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Content height, saturated for compatibility with terminal dimensions.
    /// Use [`Self::content_len`] for scroll positions in long histories.
    #[must_use]
    pub fn content_rows(&self, width: u16) -> u16 {
        u16::try_from(self.content_len(width)).unwrap_or(u16::MAX)
    }

    /// Total content length in logical rows. A prepared [`crate::Transcript`]
    /// supplies this in constant time at its measured width.
    #[must_use]
    pub fn content_len(&self, width: u16) -> usize {
        if let Some(history) = self.history.filter(|t| t.width() == width) {
            return history.content_len();
        }
        let gaps = self
            .messages
            .len()
            .saturating_sub(1)
            .saturating_mul(usize::from(TURN_GAP));
        self.messages.iter().fold(gaps, |total, m| {
            total.saturating_add(usize::from(
                Message::new(m).cache_opt(self.cache).height(width),
            ))
        })
    }

    /// Whether the offset is at the last full window — i.e. the newest
    /// turn is visible (the ai-elements `isAtBottom`, which gates the
    /// scroll-to-bottom button). A pure function of the caller-owned
    /// scroll and the layout.
    #[must_use]
    pub fn is_at_bottom(&self, area: Rect) -> bool {
        self.scroll
            .at_end(self.content_len(area.width), area.height as usize)
    }

    /// The starting row of every turn at `width` (a prefix sum over
    /// [`Message::height`] + the one-row turn gap). Internal layout shared
    /// by [`content_rows`](Self::content_rows) and
    /// [`render`](Widget::render) so they never disagree.
    #[cfg(test)]
    fn turn_starts(&self, width: u16) -> Vec<u16> {
        let mut starts = Vec::with_capacity(self.messages.len());
        let mut y: u32 = 0;
        for (i, message) in self.messages.iter().enumerate() {
            if i > 0 {
                y += u32::from(TURN_GAP);
            }
            starts.push(u16::try_from(y).unwrap_or(u16::MAX));
            y += u32::from(Message::new(message).cache_opt(self.cache).height(width));
        }
        starts
    }
}

impl Widget for Conversation<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let base = self.style;
        buf.set_style(area, base);

        // Empty state: the centred ai-elements `ConversationEmptyState`.
        if self.messages.is_empty() {
            let y = area.top() + area.height / 2;
            let row = Rect::new(area.left(), y, area.width, 1);
            let style = base.fg(Color::DarkGray);
            buf.set_style(row, style);
            rstui_widgets::Paragraph::render_runs(
                std::iter::once((self.empty_text, style)),
                rstui_core::Alignment::Center,
                None,
                row,
                buf,
            );
            return;
        }

        let width = area.width;
        let offset = self.scroll.offset();
        if let Some(history) = self.history.filter(|t| t.width() == width) {
            history.render_visible(offset, area, buf, base);
            return;
        }
        let view_top = offset;
        let view_bottom = offset.saturating_add(area.height as usize);
        let mut next = 0usize;
        for message in self.messages {
            let start = next;
            if start >= view_bottom {
                break;
            }
            let h = Message::new(message).cache_opt(self.cache).height(width) as usize;
            let end = start.saturating_add(h);
            next = end.saturating_add(usize::from(TURN_GAP));
            if end <= view_top {
                continue;
            }

            let clip_top = view_top.saturating_sub(start);
            let screen_y = area.top() as usize + start.saturating_sub(view_top);
            let visible_h = h
                .saturating_sub(clip_top)
                .min((area.bottom() as usize).saturating_sub(screen_y));
            if visible_h == 0 {
                continue;
            }

            let turn_area = Rect::new(area.left(), screen_y as u16, width, visible_h as u16);
            let turn = Message::new(message).style(base).cache_opt(self.cache);
            if clip_top == 0 {
                turn.render(turn_area, buf);
            } else {
                // Row zero is the role. The remaining offset is in body rows.
                turn.draw_body(turn_area, buf, clip_top as u16 - 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::Position;
    use serde_json::json;

    fn text_msg(role: &str, body: &str) -> UiMessage {
        UiMessage::from_value(&json!({
            "role": role,
            "parts": [{ "type": "text", "text": body }]
        }))
    }

    fn row(buf: &Buffer, y: u16, w: u16) -> String {
        (0..w)
            .map(|x| buf.get(Position::new(x, y)).unwrap().symbol)
            .collect()
    }

    fn dump(buf: &Buffer, w: u16, h: u16) -> String {
        let mut out = String::new();
        for y in 0..h {
            out.push_str(&row(buf, y, w));
            out.push('\n');
        }
        out
    }

    #[test]
    fn messages_to_markdown_is_the_ai_elements_export() {
        let msgs = vec![text_msg("user", "hi"), text_msg("assistant", "hey")];
        assert_eq!(
            messages_to_markdown(&msgs),
            "**You:** hi\n\n**Assistant:** hey"
        );
        assert_eq!(messages_to_markdown(&[]), "");
    }

    #[test]
    fn an_empty_transcript_shows_the_centred_empty_state() {
        let scroll = ScrollState::new();
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
        Conversation::new(&[], &scroll).render(buf.area(), &mut buf);
        // Row 2 (height/2) holds the centred text.
        assert!(row(&buf, 2, 20).contains("No messages yet"));
    }

    #[test]
    fn a_custom_empty_text_is_used() {
        let scroll = ScrollState::new();
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 3));
        Conversation::new(&[], &scroll)
            .empty_text("Ask away")
            .render(buf.area(), &mut buf);
        assert!(row(&buf, 1, 20).contains("Ask away"));
    }

    #[test]
    fn it_renders_the_visible_turns_top_anchored() {
        let msgs = vec![text_msg("user", "first"), text_msg("assistant", "second")];
        let scroll = ScrollState::default(); // top-anchored, offset 0
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 8));
        Conversation::new(&msgs, &scroll).render(buf.area(), &mut buf);
        let text = dump(&buf, 20, 8);
        assert!(text.contains("You"), "{text}");
        assert!(text.contains("first"), "{text}");
        assert!(text.contains("Assistant"), "{text}");
        assert!(text.contains("second"), "{text}");
    }

    #[test]
    fn content_rows_sums_turn_heights_plus_gaps() {
        let msgs = vec![text_msg("user", "a"), text_msg("assistant", "b")];
        // Each turn: role line (1) + 1 body row = 2; + 1 gap between = 5.
        assert_eq!(
            Conversation::new(&msgs, &ScrollState::new()).content_rows(20),
            5
        );
        assert_eq!(
            Conversation::new(&[], &ScrollState::new()).content_rows(20),
            0
        );
    }

    #[test]
    fn sticky_bottom_offset_shows_the_newest_turn() {
        // Many short turns; a 4-row viewport. A following ScrollState
        // (the streaming default) snaps to the end on on_content_change.
        let msgs: Vec<_> = (0..10)
            .map(|i| text_msg("assistant", &format!("msg{i}")))
            .collect();
        let area = Rect::new(0, 0, 20, 4);
        let mut scroll = ScrollState::new();
        let total = Conversation::new(&msgs, &scroll).content_rows(area.width) as usize;
        scroll.on_content_change(total, area.height as usize);

        let mut buf = Buffer::empty(area);
        Conversation::new(&msgs, &scroll).render(area, &mut buf);
        let text = dump(&buf, 20, 4);
        assert!(text.contains("msg9"), "newest turn visible: {text}");
        assert!(!text.contains("msg0"), "oldest scrolled away: {text}");
        assert!(Conversation::new(&msgs, &scroll).is_at_bottom(area));
    }

    #[test]
    fn scrolled_up_is_not_at_bottom_and_shows_older_turns() {
        let msgs: Vec<_> = (0..10)
            .map(|i| text_msg("assistant", &format!("msg{i}")))
            .collect();
        let area = Rect::new(0, 0, 20, 4);
        let mut scroll = ScrollState::new();
        let total = Conversation::new(&msgs, &scroll).content_rows(area.width) as usize;
        scroll.on_content_change(total, area.height as usize);
        scroll.scroll_to_top(); // user scrolled to the very top

        assert!(!Conversation::new(&msgs, &scroll).is_at_bottom(area));
        let mut buf = Buffer::empty(area);
        Conversation::new(&msgs, &scroll).render(area, &mut buf);
        assert!(dump(&buf, 20, 4).contains("msg0"), "oldest visible at top");
    }

    #[test]
    fn a_turn_partly_scrolled_off_the_top_still_shows_its_lower_rows() {
        // One 2-row turn (role + body); scroll past its role line by 1.
        let msgs = vec![text_msg("assistant", "bodyline")];
        let area = Rect::new(0, 0, 20, 4);
        let mut scroll = ScrollState::default();
        scroll.set_offset(1);
        scroll.clamp(
            Conversation::new(&msgs, &scroll).content_rows(area.width) as usize,
            area.height as usize,
        );
        // content is 2 rows, viewport 4 -> clamps offset back to 0.
        // Force the clip path with a taller turn instead:
        let tall = vec![text_msg(
            "assistant",
            "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii",
        )];
        let mut scroll = ScrollState::default();
        scroll.set_offset(2); // skip the role line + 1 body row
        let total = Conversation::new(&tall, &scroll).content_rows(8) as usize;
        scroll.clamp(total, 3);
        let area = Rect::new(0, 0, 8, 3);
        let mut buf = Buffer::empty(area);
        Conversation::new(&tall, &scroll).render(area, &mut buf);
        // The role line ("Assistant") is scrolled away; body wrap is shown.
        let text = dump(&buf, 8, 3);
        assert!(!text.contains("Assistant"), "role clipped: {text}");
        assert!(text.contains("cccc") || text.contains("dddd"), "{text}");
    }

    #[test]
    fn zero_area_is_a_no_op() {
        let msgs = vec![text_msg("user", "x")];
        let scroll = ScrollState::new();
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 4));
        Conversation::new(&msgs, &scroll).render(Rect::new(0, 0, 0, 0), &mut buf);
        assert!(buf.cells().iter().all(|c| c.symbol == ' '));
    }

    #[test]
    fn content_rows_is_total_at_zero_width() {
        let msgs = vec![text_msg("user", "x"), text_msg("assistant", "y")];
        // width 0 -> each Message::height is 1, + gap = 3.
        assert_eq!(
            Conversation::new(&msgs, &ScrollState::new()).content_rows(0),
            3
        );
    }

    fn id_msg(id: &str, role: &str, body: &str) -> UiMessage {
        UiMessage::from_value(&json!({
            "id": id, "role": role,
            "parts": [{ "type": "text", "text": body }]
        }))
    }

    /// The R2-AI-1 gate (perf-review-2): an attached, synced
    /// [`ConversationCache`](crate::conversation_cache::ConversationCache)
    /// must change *nothing* observable — the same `content_rows`, the
    /// same `turn_starts`, and a **byte-identical** render at every scroll
    /// position. It only removes the per-frame O(history) re-parse.
    #[test]
    fn a_synced_cache_renders_byte_identical_and_measures_the_same() {
        let msgs = vec![
            id_msg(
                "a",
                "user",
                "# Title\n\nfirst **turn** with [a link](http://e.com) and words to wrap",
            ),
            id_msg(
                "b",
                "assistant",
                "- alpha\n- beta\n- gamma delta epsilon zeta eta theta iota",
            ),
            id_msg("c", "user", "short"),
            id_msg(
                "d",
                "assistant",
                "the still-streaming last turn, a longer body that spans several rows here",
            ),
        ];
        let width = 18;
        let mut cache = ConversationCache::new();
        cache.sync_rows(&msgs, width);

        let scroll = ScrollState::new();
        let plain = Conversation::new(&msgs, &scroll);
        let cached = Conversation::new(&msgs, &scroll).cache(&cache);
        assert_eq!(plain.content_rows(width), cached.content_rows(width));
        assert_eq!(plain.turn_starts(width), cached.turn_starts(width));

        // Top, middle, and clamped-to-bottom offsets exercise the
        // above/inside/below-window branches.
        for off in [0usize, 3, 9999] {
            let mut s = ScrollState::new();
            s.set_offset(off);
            let area = Rect::new(0, 0, width, 6);
            let mut a = Buffer::empty(area);
            let mut b = Buffer::empty(area);
            Conversation::new(&msgs, &s).render(area, &mut a);
            Conversation::new(&msgs, &s)
                .cache(&cache)
                .render(area, &mut b);
            assert_eq!(a, b, "cached render must be byte-identical at offset {off}");
        }
    }
}
