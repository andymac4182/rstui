//! [`LineCache`] — the generic caller-owned, key→`Rc<[Line]>` read-through
//! memo behind [`DiagramCache`](crate::DiagramCache) and
//! [`MarkdownCache`](crate::MarkdownCache).
//!
//! Crate-internal. It is the one shared implementation of the
//! caller-owned-cache seam perf-review-3 (R3-1) calls for: the four ad-hoc
//! caches (`Entry.md_cache`, `rstui_ai::ConversationCache`, `DiagramCache`,
//! `Mermaid::from_graph`) were four spellings of *one* idea — memoise an
//! immutable, deterministic per-`(key)` `Vec<Line<'static>>` so an
//! immediate-mode (ADR 0012) widget that re-derives heavy content every
//! frame pays the derivation **once per key**, not once per frame.
//!
//! The widget output stays a pure function of its inputs: a cache hit and a
//! miss return byte-identical lines (the `compute` closure is the unchanged
//! code path); the `RefCell` only elides recomputation, it never changes
//! what is rendered. Each public wrapper gate-enforces that with a
//! cached≡uncached exactness test.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rstui_core::Line;

/// Upper bound on memoised slots. Real keys are few (a document's source ×
/// the handful of widths it is rendered at across a session); clearing
/// wholesale on overflow keeps the cache strictly bounded and total — it
/// simply re-warms lazily — rather than growing without limit over a very
/// long resized session.
const MAX_SLOTS: usize = 128;

// Keep at most this much source + row payload per layout type. Large
// one-shot layouts still render in full but cannot evict the working set.
const MAX_BYTES: usize = 16 * 1024 * 1024;

struct Layout<K, V> {
    key: K,
    value: V,
}

type SourceLayouts<K, V> = HashMap<Box<str>, Vec<Layout<K, V>>>;

// Borrowed str lookup avoids allocating a new key when a viewport switches
// between documents. The short list holds widths and style variants of the
// same source. Its length is bounded by MAX_SLOTS as well.
// Diagrams only need rows. Markdown also retains its link targets in
// the same entry so both indexes expire together on eviction or clear.
pub(crate) struct LineCache<K, V = Rc<[Line<'static>]>> {
    sources: RefCell<SourceLayouts<K, V>>,
    len: std::cell::Cell<usize>,
    bytes: std::cell::Cell<usize>,
}

impl<K, V> std::fmt::Debug for LineCache<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LineCache")
            .field("slots", &self.len.get())
            .field("bytes", &self.bytes.get())
            .finish()
    }
}

impl<K, V> Default for LineCache<K, V> {
    fn default() -> Self {
        Self {
            sources: RefCell::default(),
            len: std::cell::Cell::new(0),
            bytes: std::cell::Cell::new(0),
        }
    }
}

impl<K: Eq, V: Clone> LineCache<K, V> {
    pub(crate) fn len(&self) -> usize {
        self.len.get()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn clear(&self) {
        self.sources.borrow_mut().clear();
        self.len.set(0);
        self.bytes.set(0);
    }

    pub(crate) fn resolve_entry(
        &self,
        source: &str,
        key: K,
        compute: impl FnOnce() -> (V, usize),
    ) -> V {
        if let Some(hit) = self
            .sources
            .borrow()
            .get(source)
            .and_then(|entries| entries.iter().find(|item| item.key == key))
        {
            return hit.value.clone();
        }
        // Do not hold a RefCell borrow across nested rendering.
        let (value, payload) = compute();
        let bytes = source.len() + size_of::<Layout<K, V>>() + payload;
        if bytes > MAX_BYTES {
            return value;
        }
        if self.len() >= MAX_SLOTS || self.bytes.get() + bytes > MAX_BYTES {
            self.clear();
        }
        let entry = Layout {
            key,
            value: value.clone(),
        };
        let mut sources = self.sources.borrow_mut();
        if let Some(layouts) = sources.get_mut(source) {
            layouts.push(entry);
        } else {
            sources.insert(source.into(), vec![entry]);
        }
        self.len.set(self.len() + 1);
        self.bytes.set(self.bytes.get() + bytes);
        value
    }
}

impl<K: Eq> LineCache<K> {
    pub(crate) fn resolve(
        &self,
        source: &str,
        key: K,
        compute: impl FnOnce() -> Vec<Line<'static>>,
    ) -> Rc<[Line<'static>]> {
        self.resolve_entry(source, key, || {
            let rows: Rc<[Line<'static>]> = Rc::from(compute());
            let bytes = row_bytes(&rows);
            (rows, bytes)
        })
    }
}

pub(crate) fn row_bytes(rows: &[Line<'static>]) -> usize {
    let mut bytes = size_of_val(rows);
    for row in rows {
        bytes += row.spans.capacity() * size_of::<rstui_core::Span<'_>>();
        bytes += row.spans.iter().map(|s| s.content.len()).sum::<usize>();
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::Span;

    fn row(s: &str) -> Line<'static> {
        Line::from(Span::raw(s.to_owned()))
    }

    #[test]
    fn a_miss_computes_once_and_a_hit_reuses_the_same_rc() {
        let cache: LineCache<u16> = LineCache::default();
        let mut calls = 0;
        let first = cache.resolve("k", 40, || {
            calls += 1;
            vec![row("A"), row("B")]
        });
        let second = cache.resolve("k", 40, || {
            calls += 1;
            vec![row("SHOULD-NOT-RUN")]
        });
        assert_eq!(calls, 1, "compute ran once; the hit reused it");
        assert!(Rc::ptr_eq(&first, &second), "the same Rc is handed back");
        assert_eq!(second.len(), 2);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn distinct_keys_are_distinct_slots() {
        let cache: LineCache<u16> = LineCache::default();
        let _ = cache.resolve("k", 40, || vec![row("w40")]);
        let _ = cache.resolve("k", 80, || vec![row("w80")]);
        let _ = cache.resolve("j", 40, || vec![row("j")]);
        assert_eq!(cache.len(), 3);
        let again = cache.resolve("k", 40, || vec![row("NO")]);
        assert_eq!(again.first().unwrap().spans[0].content, "w40");
    }

    #[test]
    fn clear_drops_every_slot_and_it_rewarms() {
        let cache: LineCache<u8> = LineCache::default();
        let _ = cache.resolve("k", 1, || vec![row("x")]);
        assert!(!cache.is_empty());
        cache.clear();
        assert!(cache.is_empty());
        let mut ran = false;
        let _ = cache.resolve("k", 1, || {
            ran = true;
            vec![row("x")]
        });
        assert!(ran, "after clear the next resolve recomputes");
    }

    #[test]
    fn overflow_clears_and_stays_bounded() {
        let cache: LineCache<u32> = LineCache::default();
        for i in 0..(MAX_SLOTS as u32 + 5) {
            let _ = cache.resolve("k", i, || vec![row("r")]);
        }
        assert!(
            cache.len() <= MAX_SLOTS,
            "never grows past the bound (got {})",
            cache.len()
        );
    }
}
