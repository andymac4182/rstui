//! [`DiagramCache`] — the caller-owned `(source, width)` memo for the
//! diagrams [`Markdown::diagrams`](crate::Markdown::diagrams) embeds (the
//! UI-1/MD-1 caller-owned-cache model, ADR 0012 §P1, the
//! `rstui_ai::ConversationCache` / [`ScrollState`](rstui_core::ScrollState)
//! precedent).
//!
//! # The cost this removes
//!
//! `Markdown::diagrams(true)` rasterises every embedded ` ```mermaid `,
//! ` ```structurizr `, or ` ```canvas ` fence by **re-parsing the DSL,
//! re-running the diagram layout engine, and reading a scratch buffer back
//! to styled rows — on every frame**, because a widget is a pure projection
//! that owns nothing across frames. Unlike re-wrapping prose (cheap), a
//! diagram parse+layout is a `widget/markdown/render`-class cost *per
//! diagram*: a doc with one Mermaid + one Structurizr fence measured ~4.4 ms
//! a render, and the kitchen-sink Rich Text screen calls the layout twice a
//! frame (the `max_scroll` clamp + the render), so an *idle* animated screen
//! spent ~9 ms/frame on diagrams alone and dropped to ~9 fps.
//!
//! # The contract
//!
//! A diagram fence's body is **immutable** for a given document, so its
//! rasterised rows are a pure function of `(source, width)`. The cache
//! memoises exactly that: the first frame at a width misses and computes the
//! rows (the unchanged code path — byte-identical); every later frame is an
//! `O(1)` keyed lookup plus a cheap row clone. Because the widget owns the
//! parse (the caller never sees the individual fences, unlike
//! `rstui_ai::ConversationCache`'s message list), the memo is a
//! *read-through* one with interior mutability — the render stays a pure
//! function of its inputs (a hit and a miss produce byte-identical lines,
//! gate-enforced by the `markdown` byte-identical tests), the `RefCell`
//! only elides recomputation.
//!
//! Owned by the app's model like a
//! [`ScrollState`](rstui_core::ScrollState); attached with
//! [`Markdown::diagram_cache`](crate::Markdown::diagram_cache). **Without a
//! cache attached the widget behaves exactly as before** (a purely additive,
//! opt-in optimisation).
//!
//! ```
//! use rstui_core::{Buffer, Rect, Widget};
//! use rstui_widgets::{DiagramCache, Markdown};
//!
//! let doc = "intro\n\n```mermaid\ngraph TD\n  A --> B\n```\n";
//! // Owned by the model; lives across frames.
//! let cache = DiagramCache::new();
//!
//! // Every frame: the first misses and rasterises, the rest are O(1).
//! for _ in 0..60 {
//!     let mut buf = Buffer::empty(Rect::new(0, 0, 24, 12));
//!     Markdown::new(doc)
//!         .diagrams(true)
//!         .diagram_cache(&cache)
//!         .render(buf.area(), &mut buf);
//! }
//! assert_eq!(cache.len(), 1); // one (source,width) slot, reused 60×
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use rstui_core::Line;

use crate::line_cache::LineCache;

/// The caller-owned memo of rasterised embedded-diagram rows, keyed by the
/// fence body and the layout width. A thin wrapper over the shared generic
/// `LineCache` (perf-review-3 R3-1: one primitive, not four ad-hoc
/// caches). See the [module docs](self).
#[derive(Debug, Default)]
pub struct DiagramCache {
    inner: LineCache<(Rc<str>, u16)>,
    last_source: RefCell<Option<Rc<str>>>,
}

impl DiagramCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many `(source, width)` slots are memoised. For tests /
    /// introspection.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Whether nothing is memoised yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Drop every memoised slot (e.g. the document the diagrams live in was
    /// replaced wholesale). The next render re-warms lazily.
    pub fn clear(&self) {
        self.inner.clear();
        self.last_source.take();
    }

    /// The rasterised rows for `source` at `width`: a memoised slot if one
    /// exists, else `compute()` is run once, stored, and returned. The
    /// returned [`Rc`] is cloned (refcount bump) — the caller clones the
    /// individual [`Line`]s out of it into the document.
    ///
    /// Internal: the one seam `Markdown`'s diagram rasteriser calls. The
    /// compute closure must be deterministic in `(source, width)` so a hit
    /// and a miss are byte-identical (the gate test enforces this).
    pub(crate) fn resolve(
        &self,
        source: &str,
        width: u16,
        compute: impl FnOnce() -> Vec<Line<'static>>,
    ) -> Rc<[Line<'static>]> {
        let source = {
            let mut last = self.last_source.borrow_mut();
            if last.as_deref() != Some(source) {
                *last = Some(Rc::from(source));
            }
            Rc::clone(last.as_ref().expect("set above"))
        };
        self.inner.resolve((source, width), compute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::Span;

    fn row(s: &str) -> Line<'static> {
        Line::from(Span::raw(s.to_owned()))
    }

    #[test]
    fn a_miss_computes_and_a_hit_reuses_the_same_rows() {
        let cache = DiagramCache::new();
        let mut calls = 0;
        let first = cache.resolve("graph TD\nA-->B", 40, || {
            calls += 1;
            vec![row("A"), row("B")]
        });
        let second = cache.resolve("graph TD\nA-->B", 40, || {
            calls += 1;
            vec![row("DIFFERENT")] // must NOT run on a hit
        });
        assert_eq!(calls, 1, "compute ran once; the hit reused it");
        assert!(Rc::ptr_eq(&first, &second), "the same Rc is handed back");
        assert_eq!(second.len(), 2);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn width_and_source_are_both_part_of_the_key() {
        let cache = DiagramCache::new();
        let _ = cache.resolve("S", 40, || vec![row("w40")]);
        let _ = cache.resolve("S", 80, || vec![row("w80")]); // width differs
        let _ = cache.resolve("T", 40, || vec![row("srcT")]); // source differs
        assert_eq!(cache.len(), 3, "(source,width) is the key");
        // The width-40 slot is still the original, not overwritten.
        let again = cache.resolve("S", 40, || vec![row("SHOULD-NOT-RUN")]);
        assert_eq!(again.first().unwrap().spans[0].content, "w40");
    }

    #[test]
    fn clear_drops_every_slot_and_it_rewarms() {
        let cache = DiagramCache::new();
        let _ = cache.resolve("S", 10, || vec![row("x")]);
        assert!(!cache.is_empty());
        cache.clear();
        assert!(cache.is_empty());
        let mut ran = false;
        let _ = cache.resolve("S", 10, || {
            ran = true;
            vec![row("x")]
        });
        assert!(ran, "after clear the next resolve recomputes");
    }

    // The MAX_SLOTS overflow bound is a `LineCache` property, exercised
    // generically in `line_cache::tests::overflow_clears_and_stays_bounded`.
}
