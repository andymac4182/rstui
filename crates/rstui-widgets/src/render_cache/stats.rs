use super::{ACTIVE, RenderCache};

/// Completed lookups since construction, clearing the cache or resetting
/// the counters. Both counts saturate.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct CacheLookups {
    /// Reused an existing result.
    pub hits: u64,
    /// Computed a result, including computations too large to retain.
    pub misses: u64,
}

impl CacheLookups {
    /// Percentage of hits, absent until the first lookup.
    #[must_use]
    pub fn hit_percent(self) -> Option<f64> {
        let total = self.hits as f64 + self.misses as f64;
        (total != 0.0).then(|| 100.0 * self.hits as f64 / total)
    }
}

/// Cumulative read-through statistics for one [`RenderCache`]. Available
/// with the `cache-stats` feature. Counts layout lookups, not frames, row
/// repaints or explicitly supplied widget caches. Skipping layout for a
/// single plain Markdown row does not perform a lookup.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct RenderStats {
    /// Markdown source, options and width.
    pub markdown: CacheLookups,
    /// Generic source and key pairs resolved by [`RenderCache::lines`].
    pub lines: CacheLookups,
    /// Rasterized diagram drawings.
    pub diagrams: CacheLookups,
    /// Number of registered storage types, including scratch buffers.
    /// A type may retain a number of entries.
    pub resources: usize,
}

impl RenderCache {
    /// Read this cache's statistics between draws.
    #[must_use]
    pub fn stats(&self) -> RenderStats {
        RenderStats {
            resources: self.resources.len(),
            ..self.stats
        }
    }

    /// Read the innermost active render scope. Useful for an inspector
    /// drawn in the same application loop as the widgets it describes.
    #[must_use]
    pub fn current_stats() -> Option<RenderStats> {
        ACTIVE.with_borrow(|active| active.as_ref().map(Self::stats))
    }

    /// Restart measurement while preserving all warmed entries.
    pub fn reset_stats(&mut self) {
        self.stats = RenderStats::default();
    }

    pub(crate) fn record(which: fn(&mut RenderStats) -> &mut CacheLookups, hit: bool) {
        ACTIVE.with_borrow_mut(|active| {
            if let Some(cache) = active {
                let counts = which(&mut cache.stats);
                let counter = if hit {
                    &mut counts.hits
                } else {
                    &mut counts.misses
                };
                *counter = counter.saturating_add(1);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Markdown, MarkdownCache, Mermaid};
    use rstui_core::{Buffer, Rect, Widget};

    #[test]
    fn counts_only_scoped_lookups_and_preserves_the_warm_cache_on_reset() {
        assert_eq!(RenderCache::current_stats(), None);
        let mut cache = RenderCache::new();
        let mut child = RenderCache::new();
        let area = Rect::new(4, 2, 60, 12);
        let mut buf = Buffer::empty(area);
        let md = || Markdown::new("# Heading\n\n**body**").line_count(24);
        let lines = || RenderCache::lines("body", 0u16, Vec::new).unwrap();
        cache.scope(|| {
            for _ in 0..3 {
                md();
                lines();
                Mermaid::new("flowchart LR\n A --> B").render(area, &mut buf);
            }
            let stats = RenderCache::current_stats().unwrap();
            let expected = CacheLookups { hits: 2, misses: 1 };
            assert_eq!(stats.markdown, expected);
            assert_eq!(stats.lines, expected);
            assert_eq!(stats.diagrams, expected);
            assert!(stats.resources >= 3);
            let _ = Markdown::new("# explicit")
                .cache(&MarkdownCache::new())
                .line_count(40);
            let _ = Markdown::new("plain").line_count(30);
            child.scope(md);
            assert_eq!(child.stats().markdown, CacheLookups { hits: 0, misses: 1 });
            assert_eq!(RenderCache::current_stats(), Some(stats));
        });
        assert_eq!(RenderCache::current_stats(), None);
        cache.reset_stats();
        assert_eq!(cache.stats().markdown.hit_percent(), None);
        cache.scope(md);
        assert_eq!(cache.stats().markdown.hit_percent(), Some(100.0));
        cache.clear();
        assert_eq!(cache.stats(), RenderStats::default());
    }

    #[test]
    fn nested_computations_count_each_key_and_can_read_the_counters() {
        let mut cache = RenderCache::new();
        cache.scope(|| {
            for _ in 0..2 {
                let _ = RenderCache::lines("outer", 1u8, || {
                    let _ = RenderCache::lines("inner", 2u8, Vec::new);
                    assert_eq!(RenderCache::current_stats().unwrap().lines.misses, 1);
                    Vec::new()
                });
            }
        });
        assert_eq!(cache.stats().lines, CacheLookups { hits: 1, misses: 2 });
    }
}
