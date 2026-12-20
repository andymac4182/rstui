//! [`MarkdownCache`] — the caller-owned per-`(source, width, …)` memo for
//! [`Markdown::lines`](crate::Markdown::lines) (perf-review-3 R3-2, the
//! UI-1/MD-1 caller-owned-cache model, ADR 0012 §P1; the
//! [`DiagramCache`](crate::DiagramCache) / `LineCache` shape).
//!
//! # The cost this removes
//!
//! `Markdown` is immediate-mode pure projection: `lines(width)` runs the
//! whole hand-written CommonMark parser (`collect_defs` + `blocks_into`)
//! **and** the width-aware layout (`layout_blocks`) **every frame** —
//! ~1.5 ms for the benchmark document (`widget/markdown/render`). Computing
//! the scroll limit and then drawing can incur this cost twice per frame.
//!
//! # The contract
//!
//! A document's rendered lines are a pure, deterministic function of
//! **(source, width, focused-link, `diagrams`, theme)** — every input
//! `lines()` reads. The cache memoises exactly that tuple: the first frame
//! at a given key misses and computes it on the **unchanged code path**
//! (byte-identical). Subsequent frames compare the source by value, then
//! paint only visible rows by reference. The same layout records the screen
//! columns of wrapped link labels. Mouse moves use those rows directly and
//! never need a second parse on a hit. `focused_link` and [`MarkdownTheme`]
//! are part of the key because the parse itself depends on them (a
//! source-only cache would render stale link highlighting — the real
//! review-1 *MD-1 wrinkle*, here made explicit and impossible to get
//! wrong).
//!
//! Owned by the app's model like a
//! [`ScrollState`](rstui_core::ScrollState); attached with
//! [`Markdown::cache`](crate::Markdown::cache). **Without a cache attached
//! the widget behaves exactly as before** — a purely additive, opt-in
//! optimisation, gate-enforced byte-identical (`markdown_cache_*` tests).
//!
//! ```
//! use rstui_core::{Buffer, Rect, Widget};
//! use rstui_widgets::{Markdown, MarkdownCache};
//!
//! let doc = "# Title\n\nA *paragraph* with a [link](x) and a list:\n\n- a\n- b\n";
//! let cache = MarkdownCache::new(); // owned by the model, lives across frames
//! for _ in 0..120 {
//!     let mut buf = Buffer::empty(Rect::new(0, 0, 32, 16));
//!     Markdown::new(doc).cache(&cache).render(buf.area(), &mut buf);
//! }
//! assert_eq!(cache.len(), 1); // parsed+laid-out once, reused 120×
//! ```

use std::rc::Rc;

use rstui_core::{Line, RowCache};

use crate::MarkdownTheme;
use crate::line_cache::{LineCache, row_bytes};
use crate::markdown::LinkIndex;

#[derive(Debug, Clone)]
pub(crate) struct CachedMarkdown {
    pub(crate) rows: Rc<[Line<'static>]>,
    pub(crate) targets: Option<Rc<LinkIndex>>,
}

/// The complete set of inputs [`Markdown::lines`](crate::Markdown::lines)
/// derives its output from — the exact cache key (no value-side
/// re-verification: an identical key *is* an identical render).
///
/// `diagram_cache` is deliberately **not** here: attaching a
/// [`DiagramCache`](crate::DiagramCache) only memoises work *inside* the
/// computation, it never changes the produced lines, so it is not an input
/// to the result.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MdKey {
    width: u16,
    focused_link: Option<usize>,
    diagrams: bool,
    theme: MarkdownTheme,
}

/// The caller-owned memo of a [`Markdown`](crate::Markdown) document's
/// laid-out lines. See the [module docs](self).
#[derive(Debug, Default)]
pub struct MarkdownCache {
    inner: LineCache<MdKey, CachedMarkdown>,
    pub(crate) window: RowCache,
}

impl MarkdownCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many distinct `(source, width, …)` renders are memoised. For
    /// tests / introspection.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Whether nothing is memoised yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Drop every memoised render (the document was replaced wholesale).
    /// The next frame re-warms lazily.
    pub fn clear(&self) {
        self.inner.clear();
        self.window.clear();
    }

    /// The laid-out lines for this exact `(source, width, focused_link,
    /// diagrams, theme)`: a memoised slot if one exists, else `compute()`
    /// runs once on the unchanged `lines()` path, is stored, and returned.
    ///
    /// Internal: the one seam [`Markdown::lines`](crate::Markdown::lines)
    /// calls. `compute` is the unmodified parse+layout, so a hit and a miss
    /// are byte-identical (gate-enforced).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve(
        &self,
        source: &str,
        width: u16,
        focused_link: Option<usize>,
        diagrams: bool,
        theme: &MarkdownTheme,
        compute: impl FnOnce() -> (Vec<Line<'static>>, LinkIndex),
    ) -> CachedMarkdown {
        self.inner.resolve_entry(
            source,
            MdKey {
                width,
                focused_link,
                diagrams,
                theme: *theme,
            },
            || {
                let (rows, index) = compute();
                let rows: Rc<[Line<'static>]> = rows.into();
                let mut bytes = row_bytes(&rows);
                let targets = (!index.is_empty()).then(|| {
                    bytes += index.bytes();
                    Rc::new(index)
                });
                (CachedMarkdown { rows, targets }, bytes)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_targets_follow_cached_rows_across_scroll_width_focus_and_source_changes() {
        use crate::{Block, Markdown, RenderCache};
        use rstui_core::{Buffer, Position, Rect, Widget};

        let source = format!("{}\n\n[doc]: /ref", "# [Title](#here)\n\n> [wide 文 label][doc] after [x](/x)\n\n- item [a](a)\n\n| text | column |\n| --- | --- |\n| [abc](b) | [cd](c) |\n\n".repeat(32));
        let changed = source.replace("/ref", "/alt");
        let cache = MarkdownCache::new();
        let mut scoped = RenderCache::default();
        for text in [&source, &changed] {
            for w in [13, 67, 400] {
                let area = Rect::new(4, 5, w, 13);
                let inner = Block::bordered().inner(area);
                let mut buf = Buffer::empty(area);
                let base = Markdown::new(text.as_str())
                    .block(Block::bordered())
                    .focused_link(1);
                let doc = base.prepare(inner.width);
                for offset in [0, 1, 4, 15, 122, 0, usize::MAX] {
                    let view = base.clone().scroll_rows(offset);
                    let expected: Vec<_> = doc.link_regions(inner, offset).collect();
                    let verify = |md: &Markdown<'_>, buf: &mut Buffer| {
                        md.clone().render(area, buf);
                        assert_eq!(md.link_regions(area), expected);
                        for region in &expected {
                            let i = region.index;
                            for x in [region.rect.left(), region.rect.right() - 1] {
                                let pos = Position::new(x, region.rect.top());
                                assert_eq!(
                                    md.with_link_at(pos, area, |i, url| (i, url.to_owned())),
                                    Some((i, doc.links()[i].href.to_string()))
                                );
                            }
                        }
                        assert_eq!(md.link_at(Position::new(4, 5), area), None);
                        let point = Position::new(6, 7);
                        assert_eq!(md.link_at(point, area), doc.link_at(point, inner, offset));
                    };
                    verify(&view.clone().cache(&cache), &mut buf);
                    scoped.scope(|| verify(&view, &mut buf));
                }
            }
        }
        assert_eq!(cache.len(), 6);
    }

    #[test]
    fn link_callback_can_invalidate_and_resolve_another_document() {
        use crate::Markdown;
        use rstui_core::{Position, Rect};
        let cache = MarkdownCache::new();
        let area = Rect::new(0, 0, 40, 5);
        let point = Position::new(0, 0);
        let source = "[read](/long)\n\n".repeat(250);
        let md = Markdown::new(source.as_str()).cache(&cache);
        assert_eq!(
            md.with_link_at(point, area, |i, url| {
                cache.clear();
                assert_eq!(
                    Markdown::new("[go](next)")
                        .cache(&cache)
                        .link_at(point, area),
                    Some(0)
                );
                assert_eq!(url, "/long");
                i
            }),
            Some(0)
        );
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn opaque_scrolling_matches_fresh_composition_over_blank_cells() {
        use crate::{Block, Markdown};
        use rstui_core::{Buffer, Cell, Color, Modifier, Rect, Style, Widget};
        let cache = MarkdownCache::new();
        let src = "# Title\n\n- **bold** word\n- [read](x)\n\ntext\n\n---\n\n".repeat(15);
        let mut seed = Cell::new('@');
        seed.modifier = Modifier::REVERSED;
        seed.bg = Color::LightGreen;
        for text in [src.as_str(), "different", "", src.as_str()] {
            for color in [Color::Red, Color::Yellow] {
                for area in [
                    Rect::new(5, 2, 23, 9),
                    Rect::new(0, 0, 16, 7),
                    Rect::new(1, 1, 16, 7),
                    Rect::new(0, 5, 2, 2),
                ] {
                    for n in [0, 1, 2, 3, 9, 8, 7, 7, 12, 18, 200, usize::MAX, 0] {
                        let screen = Rect::new(4, 2, 18, 10);
                        let mut expected = Buffer::filled(screen, seed);
                        let mut actual = expected.clone();
                        let block = Block::bordered().style(Style::new().bg(Color::Blue));
                        expected.clear_region(block.inner(area));
                        let mut md = Markdown::new(text)
                            .scroll_rows(n)
                            .style(Style::new().fg(color))
                            .block(block);
                        if n == 9 {
                            md = md.focused_link(0);
                        }
                        md.clone().render(area, &mut expected);
                        md.cache(&cache).opaque(true).render(area, &mut actual);
                        assert_eq!(actual.cells(), expected.cells(), "offset {n}, {area:?}");
                    }
                }
            }
        }
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn the_full_input_tuple_is_the_key() {
        let cache = MarkdownCache::new();
        let theme = MarkdownTheme::default();
        let other = MarkdownTheme {
            link: rstui_core::Style::new().fg(rstui_core::Color::Red),
            ..MarkdownTheme::default()
        };

        let mk = |tag: &'static str| {
            move || {
                (
                    vec![Line::from(rstui_core::Span::raw(tag))],
                    LinkIndex::default(),
                )
            }
        };
        // Base render.
        let _ = cache.resolve("src", 40, None, false, &theme, mk("base"));
        // A hit: identical key reuses it (compute must not run).
        let hit = cache.resolve("src", 40, None, false, &theme, mk("NO"));
        assert_eq!(hit.rows.first().unwrap().spans[0].content, "base");
        assert_eq!(cache.len(), 1);
        // Each of the five inputs is part of the key ⇒ a distinct slot.
        let _ = cache.resolve("OTHER", 40, None, false, &theme, mk("a"));
        let _ = cache.resolve("src", 41, None, false, &theme, mk("b"));
        let _ = cache.resolve("src", 40, Some(0), false, &theme, mk("c"));
        let _ = cache.resolve("src", 40, None, true, &theme, mk("d"));
        let _ = cache.resolve("src", 40, None, false, &other, mk("e"));
        assert_eq!(cache.len(), 6, "source/width/focus/diagrams/theme all key");
    }

    #[test]
    fn clear_drops_slots_and_rewarms() {
        let cache = MarkdownCache::new();
        let t = MarkdownTheme::default();
        let _ = cache.resolve("s", 10, None, false, &t, || {
            (vec![Line::default()], LinkIndex::default())
        });
        assert!(!cache.is_empty());
        cache.clear();
        assert!(cache.is_empty());
        let mut ran = false;
        let _ = cache.resolve("s", 10, None, false, &t, || {
            ran = true;
            (vec![Line::default()], LinkIndex::default())
        });
        assert!(ran, "after clear the next resolve recomputes");
    }
}
