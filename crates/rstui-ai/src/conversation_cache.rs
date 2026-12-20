//! [`ConversationCache`] — the caller-owned per-message height memo for
//! [`Conversation`](crate::conversation::Conversation) /
//! [`Message`](crate::message::Message) (the UI-1/MD-1 caller-owned-cache
//! model, ADR 0012 §P1, the [`ScrollState`](rstui_core::ScrollState)
//! precedent).
//!
//! # The cost this removes
//!
//! Calculating a turn height can require a complete Markdown parse and
//! layout. The renderer walks the transcript until it reaches the bottom
//! of the viewport. Measuring the total height visits all messages.
//! [`sync`](ConversationCache::sync) retains only the heights.
//! [`sync_rows`](ConversationCache::sync_rows) also keeps the laid-out
//! Markdown rows for completed turns, so scrolling can borrow them.
//!
//! # The contract (acp-client `refresh_md_cache`, verbatim)
//!
//! The reducer calls [`sync`](ConversationCache::sync) **once per
//! `update`** (never in `view`); the widgets only *read* the cache (a
//! shared `&ConversationCache`, no interior mutability). **Only the last
//! message can change** in an append-only chat transcript — a streamed
//! turn appends to the last message, older turns are immutable. So:
//!
//! - every **non-last** message with a stable non-empty
//!   [`id`](crate::model::UiMessage::id) is measured **once** per
//!   width and content. Height-only slots check a fingerprint. Prepared
//!   slots compare the stored role and parts directly.
//! - the **last** (still-streaming) message is **never cached** — the
//!   widget re-measures it fresh every frame, so the output is
//!   **byte-identical** to the no-cache path;
//! - a message with an empty `id` is never cached (no stable key) — also
//!   re-measured fresh;
//! - a cache miss (no slot, different width or changed content)
//!   recomputes **exactly** [`Message::height`](crate::message::Message::height)'s
//!   formula, so a hit and a miss return the same number.
//!
//! Without a cache attached the widgets behave exactly as before (this is
//! a purely additive, opt-in optimization). The
//! `cache_height_equals_a_fresh_measure_for_every_non_last_message` and
//! the conversation byte-identical tests gate-enforce the exactness.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use rstui_widgets::Markdown;

use crate::message::with_body;
use crate::model::{UiMessage, UiPart};

/// One memoized measurement: the message identity it was computed for and
/// the row height at a width. Co-located by `id` so a front-drain
/// (`cap_transcript`-style history trim) drops only the evicted ids.
#[derive(Debug, Clone)]
struct Slot {
    /// Cheap structural fingerprint of the message (see [`fingerprint`]).
    fp: u64,
    /// The width the height was measured at.
    width: u16,
    /// `Message::row_count(width)` for the message at that width.
    height: usize,
    live: bool,
    prepared: Option<Box<Prepared>>,
}

#[derive(Debug, Clone)]
struct Prepared {
    role: crate::model::Role,
    parts: Vec<UiPart>,
    rows: Vec<rstui_core::Line<'static>>,
}

impl Slot {
    fn matches(&self, message: &UiMessage, width: u16) -> bool {
        self.width == width
            && match self.prepared.as_ref() {
                Some(prepared) => prepared.role == message.role && prepared.parts == message.parts,
                None => self.fp == fingerprint(message),
            }
    }
}

/// Hash the displayed content, including line breaks, links and tool
/// labels. Equal byte lengths do not imply equal Markdown heights. Avoid
/// allocating a concatenated body just to check a height-only cache.
fn fingerprint(message: &UiMessage) -> u64 {
    #[derive(Default)]
    struct Sink(std::collections::hash_map::DefaultHasher);
    impl std::fmt::Write for Sink {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    let mut sink = Sink::default();
    std::mem::discriminant(&message.role).hash(&mut sink.0);
    for (i, part) in message.parts.iter().enumerate() {
        if i != 0 {
            sink.0.write(b"\n\n")
        }
        crate::message::write_part(&mut sink, part);
    }
    sink.0.finish()
}

/// `Message::row_count`'s exact formula, factored so a cache miss and
/// [`sync`](ConversationCache::sync) compute byte-identical heights.
#[must_use]
pub(crate) fn measure_height(message: &UiMessage, width: u16) -> usize {
    if width == 0 {
        return 1;
    }
    let body_rows = with_body(message, |body| {
        Markdown::new(body)
            .streaming(crate::message::streaming(message))
            .line_count(width)
    });
    body_rows.saturating_add(1)
}

/// The caller-owned per-message height memo a
/// [`Conversation`](crate::conversation::Conversation) /
/// [`Message`](crate::message::Message) optionally projects (the UI-1/MD-1
/// model). Owned by the app's model like a
/// [`ScrollState`](rstui_core::ScrollState); the reducer drives it with
/// [`sync`](Self::sync) in `update`, the widget reads it in `view`.
///
/// # Example
///
/// ```
/// use rstui_core::scroll::ScrollState;
/// use rstui_core::{Buffer, Rect, Widget};
/// use rstui_ai::conversation::Conversation;
/// use rstui_ai::conversation_cache::ConversationCache;
/// use rstui_ai::model::UiMessage;
/// use serde_json::json;
///
/// let msgs: Vec<UiMessage> = (0..3)
///     .map(|i| UiMessage::from_value(&json!({
///         "id": format!("m{i}"), "role": "assistant",
///         "parts": [{ "type": "text", "text": "hello" }]
///     })))
///     .collect();
///
/// // Owned by the model; the reducer calls this once per `update`.
/// let mut cache = ConversationCache::new();
/// let content_width = 40;
/// cache.sync(&msgs, content_width);
///
/// // The widget only reads it (byte-identical to no cache).
/// let scroll = ScrollState::new();
/// let mut buf = Buffer::empty(Rect::new(0, 0, content_width, 8));
/// Conversation::new(&msgs, &scroll)
///     .cache(&cache)
///     .render(buf.area(), &mut buf);
/// ```
#[derive(Debug, Default, Clone)]
pub struct ConversationCache {
    /// Index by ID, then verify content without searching the history.
    slots: HashMap<String, Slot>,
}

impl ConversationCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Re-measure the cacheable (non-last, stable-id) messages at
    /// `width`, **once per `update`** (the acp-client `refresh_md_cache`
    /// contract). The last message is left uncached (it streams), so a
    /// cached render is byte-identical to an uncached one. Slots whose id
    /// is no longer a non-last message are dropped (a history trim or an
    /// edit), so the cache never unboundedly grows or serves a stale id.
    pub fn sync(&mut self, messages: &[UiMessage], width: u16) {
        self.update(messages, width, false);
    }

    /// Caches heights and styled Markdown rows for every non-last turn
    /// with a stable ID. Each slot retains the original parts for an exact
    /// content check, plus the laid-out rows. Use with a bounded transcript
    /// when the memory cost is preferable to parsing again on scroll.
    /// Calling [`sync`](Self::sync) switches back to heights only.
    pub fn sync_rows(&mut self, messages: &[UiMessage], width: u16) {
        self.update(messages, width, true);
    }

    fn update(&mut self, messages: &[UiMessage], width: u16, prepare: bool) {
        // Mark retained slots in place. Avoid constructing a set of IDs for
        // every streamed token, even when only the tail has changed.
        for message in &messages[..messages.len().saturating_sub(1)] {
            if message.id.is_empty() {
                continue;
            }
            if let Some(slot) = self.slots.get_mut(&message.id) {
                if slot.matches(message, width) && (!prepare || slot.prepared.is_some()) {
                    slot.live = true;
                    if !prepare {
                        slot.prepared = None;
                    }
                    continue;
                }
            }
            let prepared = prepare.then(|| {
                Box::new(Prepared {
                    role: message.role,
                    parts: message.parts.clone(),
                    rows: with_body(message, |body| Markdown::new(body).lines(width)),
                })
            });
            let height = prepared.as_ref().map_or_else(
                || measure_height(message, width),
                |p| p.rows.len().saturating_add(1),
            );
            self.slots.insert(
                message.id.clone(),
                Slot {
                    fp: fingerprint(message),
                    width,
                    height,
                    live: true,
                    prepared,
                },
            );
        }
        self.slots.retain(|_, slot| std::mem::take(&mut slot.live));
    }

    pub(crate) fn rows(
        &self,
        message: &UiMessage,
        width: u16,
    ) -> Option<&[rstui_core::Line<'static>]> {
        let slot = self.slots.get(&message.id)?;
        let prepared = slot.prepared.as_ref()?;
        slot.matches(message, width)
            .then_some(prepared.rows.as_slice())
    }

    /// The memoized `Message::height(width)` for `message`, or `None` for
    /// a miss (uncached id — empty / the streaming last turn / evicted —
    /// or a width/fingerprint change). A miss tells the widget to measure
    /// fresh, which yields the same number (the cache stores exactly
    /// `Message::height`'s formula, so a hit and a miss never disagree).
    #[must_use]
    pub fn height(&self, message: &UiMessage, width: u16) -> Option<u16> {
        self.row_count(message, width)
            .map(|n| u16::try_from(n).unwrap_or(u16::MAX))
    }

    /// Memoized logical height without terminal coordinate truncation.
    #[must_use]
    pub fn row_count(&self, message: &UiMessage, width: u16) -> Option<usize> {
        if message.id.is_empty() {
            return None;
        }
        let s = self.slots.get(&message.id)?;
        s.matches(message, width).then_some(s.height)
    }

    /// How many messages are currently memoized (the cacheable history
    /// size — every non-last stable-id turn). For tests / introspection.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether nothing is memoized yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Message;
    use serde_json::json;

    fn msg(id: &str, role: &str, body: &str) -> UiMessage {
        UiMessage::from_value(&json!({
            "id": id, "role": role,
            "parts": [{ "type": "text", "text": body }]
        }))
    }

    /// The gate test (the acp-client
    /// `agent_md_cache_equals_a_fresh_parse_for_every_non_last_entry`
    /// analog): after a `sync`, every non-last message's cached height is
    /// **exactly** a fresh `Message::height`, and the last/streaming
    /// message is never cached.
    #[test]
    fn cache_height_equals_a_fresh_measure_for_every_non_last_message() {
        let msgs = vec![
            msg(
                "a",
                "user",
                "# Heading\n\nA **bold** word and a [link](http://e.com).\n",
            ),
            msg(
                "b",
                "assistant",
                "para one\n\npara two with more words to wrap around\n",
            ),
            msg("c", "user", "- alpha\n- beta\n- gamma\n"),
            msg("d", "assistant", "the streaming last turn, never cached"),
        ];
        let width = 24;
        let mut cache = ConversationCache::new();
        cache.sync(&msgs, width);

        let n = msgs.len();
        for (i, m) in msgs.iter().enumerate() {
            let fresh = Message::new(m).height(width); // no cache attached
            if i + 1 == n {
                assert_eq!(cache.height(m, width), None, "last turn must be uncached");
            } else {
                assert_eq!(
                    cache.height(m, width),
                    Some(fresh),
                    "non-last message {i} cache must equal a fresh measure"
                );
            }
        }
        // Three non-last cacheable turns memoized.
        assert_eq!(cache.len(), n - 1);
    }

    #[test]
    fn a_width_change_invalidates_and_re_measures() {
        let msgs = vec![
            msg(
                "a",
                "assistant",
                "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj",
            ),
            msg("b", "user", "tail"),
        ];
        let mut cache = ConversationCache::new();
        cache.sync(&msgs, 12);
        let narrow = cache.height(&msgs[0], 12);
        // Stale width is a miss (not a wrong number).
        assert_eq!(cache.height(&msgs[0], 40), None);
        cache.sync(&msgs, 40);
        let wide = cache.height(&msgs[0], 40);
        assert_eq!(narrow, Some(Message::new(&msgs[0]).height(12)));
        assert_eq!(wide, Some(Message::new(&msgs[0]).height(40)));
        assert!(narrow.unwrap() >= wide.unwrap(), "narrower wraps taller");
    }

    #[test]
    fn cached_rows_track_equal_length_edits_and_are_released_in_height_mode() {
        let mut turns = [msg("a", "user", "abc def"), msg("b", "assistant", "tail")];
        let mut cache = ConversationCache::new();
        cache.sync_rows(&turns, 20);
        assert!(cache.rows(&turns[1], 20).is_none());
        assert!(cache.rows(&turns[0], 10).is_none());
        let rows = cache.rows(&turns[0], 20).unwrap().as_ptr();
        cache.sync_rows(&turns, 20);
        assert_eq!(cache.rows(&turns[0], 20).unwrap().as_ptr(), rows);
        turns[0] = msg("a", "user", "abc\ndef");
        assert_eq!(cache.height(&turns[0], 20), None);
        assert!(cache.rows(&turns[0], 20).is_none());
        cache.sync_rows(&turns, 20);
        assert_eq!(
            cache.height(&turns[0], 20),
            Some(Message::new(&turns[0]).height(20))
        );
        cache.sync(&turns, 20);
        assert!(cache.rows(&turns[0], 20).is_none());
        assert!(cache.height(&turns[0], 20).is_some());
    }

    #[test]
    fn an_empty_id_is_never_cached() {
        let msgs = vec![msg("", "assistant", "no id here"), msg("z", "user", "tail")];
        let mut cache = ConversationCache::new();
        cache.sync(&msgs, 20);
        assert_eq!(cache.height(&msgs[0], 20), None);
        assert!(cache.is_empty(), "no stable key → nothing memoized");
    }

    #[test]
    fn a_history_trim_evicts_dropped_ids() {
        let mut msgs: Vec<_> = (0..5)
            .map(|i| msg(&format!("m{i}"), "assistant", "some body text here"))
            .collect();
        let mut cache = ConversationCache::new();
        cache.sync(&msgs, 30);
        assert_eq!(cache.len(), 4); // m0..m3 (m4 is the last)
        // Drain the oldest two (a cap_transcript-style front trim).
        msgs.drain(0..2);
        cache.sync(&msgs, 30);
        // Only m2, m3 remain cacheable (m4 still last); m0/m1 evicted.
        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache.height(&msgs[0], 30),
            Some(Message::new(&msgs[0]).height(30))
        );
    }

    #[test]
    fn same_length_edits_can_change_the_number_of_lines() {
        let mut msgs = vec![msg("a", "user", "abcde"), msg("b", "assistant", "tail")];
        let mut cache = ConversationCache::new();
        cache.sync(&msgs, 40);
        let old = cache.height(&msgs[0], 40).unwrap();
        msgs[0] = msg("a", "user", "a\n\nbc");
        assert_eq!(cache.height(&msgs[0], 40), None);
        cache.sync(&msgs, 40);
        assert!(cache.height(&msgs[0], 40).unwrap() > old);
    }

    #[test]
    fn a_changed_fingerprint_is_a_miss_until_resynced() {
        let mut msgs = vec![
            msg("a", "assistant", "original"),
            msg("b", "user", "tail one"),
        ];
        let mut cache = ConversationCache::new();
        cache.sync(&msgs, 20);
        assert!(cache.height(&msgs[0], 20).is_some());
        // An out-of-band edit to a non-last message (rare; defense).
        msgs[0] = msg("a", "assistant", "a much longer replacement body now");
        assert_eq!(
            cache.height(&msgs[0], 20),
            None,
            "stale fp → miss, not wrong"
        );
        cache.sync(&msgs, 20);
        assert_eq!(
            cache.height(&msgs[0], 20),
            Some(Message::new(&msgs[0]).height(20))
        );
    }
}
