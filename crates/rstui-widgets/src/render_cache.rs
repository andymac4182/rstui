//! Caller-owned storage for repeated *synchronous* renders.
//!
//! A `RenderCache` belongs to one application or document. Entering its
//! scope temporarily makes that storage available to composed widgets on
//! the calling thread. The thread keeps no cache between calls. Nested
//! scopes, unwinding, and independent apps on the same thread are isolated.
//! Pass a closure that actually draws. Returning a future from the closure
//! would end the scope before polling it.
//!
//! ```
//! use rstui_core::{Buffer, Rect, Widget};
//! use rstui_widgets::{Markdown, RenderCache};
//! let mut cache = RenderCache::new();
//! let mut buf = Buffer::empty(Rect::new(0, 0, 80, 24));
//! for offset in 0..2 {
//!     buf.reset();
//!     cache.scope(|| {
//!         Markdown::new("# Title\n\n*Body*").scroll(offset).render(buf.area(), &mut buf);
//!     });
//! }
//! cache.clear(); // release retained documents
//! ```

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use rstui_core::Line;

use crate::line_cache::LineCache;

#[cfg(feature = "cache-stats")]
mod stats;
#[cfg(feature = "cache-stats")]
pub use stats::{CacheLookups, RenderStats};

thread_local! {
    static ACTIVE: RefCell<Option<RenderCache>> = const { RefCell::new(None) };
}

/// Reuses bounded layout and raster caches across widget calls. First draws
/// and cache misses may allocate. An explicit widget cache takes precedence.
/// Source text stays in this object until eviction, `clear`, or drop.
#[derive(Default, Debug)]
pub struct RenderCache {
    // A small number of different layout types. One Rc per type lets
    // nested widgets resolve other types without holding a registry borrow.
    resources: Vec<Rc<dyn Any>>,
    #[cfg(feature = "cache-stats")]
    stats: RenderStats,
}

impl RenderCache {
    /// Empty, with no storage allocated.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops all retained sources, layouts, and scratch storage.
    pub fn clear(&mut self) {
        self.resources.clear();
        #[cfg(feature = "cache-stats")]
        self.reset_stats();
    }

    /// Makes this cache available for the duration of a synchronous draw or loop.
    pub fn scope<R>(&mut self, draw: impl FnOnce() -> R) -> R {
        struct Restore<'a> {
            owner: &'a mut RenderCache,
            outer: Option<RenderCache>,
        }
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                *self.owner = ACTIVE.replace(self.outer.take()).unwrap_or_default();
            }
        }
        let outer = ACTIVE.replace(Some(std::mem::take(self)));
        let _guard = Restore { owner: self, outer };
        draw()
    }

    pub(crate) fn active() -> bool {
        ACTIVE.with_borrow(Option::is_some)
    }

    pub(crate) fn resource<T: Default + 'static>() -> Option<Rc<T>> {
        // A Default implementation may itself compose widgets. Never run it
        // with an outstanding borrow of the thread's active cache.
        let existing = ACTIVE.with_borrow(|active| {
            let cache = active.as_ref()?;
            Some(cache.resources.iter().find(|r| r.is::<T>()).cloned())
        })?;
        if let Some(value) = existing {
            return value.downcast::<T>().ok();
        }
        let value = Rc::new(T::default());
        ACTIVE.with_borrow_mut(|active| {
            active.as_mut()?.resources.push(value.clone());
            Some(value)
        })
    }

    /// Borrows caller-owned scratch for one operation. Each type starts at
    /// its default. Clear previous contents before use and bound retained
    /// capacity when handling untrusted sizes. A scope reuses separate
    /// storage for up to 16 simultaneous borrows of each type. Outside a
    /// scope or beyond that depth, the value is temporary.
    pub fn with_scratch<T: Default + 'static, R>(use_buffer: impl FnOnce(&mut T) -> R) -> R {
        let Some(slot) = Self::resource::<RefCell<T>>() else {
            return use_buffer(&mut T::default());
        };
        if let Ok(mut value) = slot.try_borrow_mut() {
            return use_buffer(&mut value);
        }
        Self::nested_scratch(use_buffer)
    }

    fn nested_scratch<T: Default + 'static, R>(use_buffer: impl FnOnce(&mut T) -> R) -> R {
        // The usual single borrow needs neither a list nor an extra indirection.
        // Don't hold the registry or list borrow while running user code.
        #[derive(Default)]
        struct Spares<T>(RefCell<Vec<Rc<RefCell<T>>>>);
        let pool = Self::resource::<Spares<T>>().expect("active render scope");
        let existing = pool
            .0
            .borrow()
            .iter()
            .find(|v| Rc::strong_count(v) == 1)
            .cloned();
        let spare = existing.unwrap_or_else(|| {
            let value = Rc::new(RefCell::new(T::default()));
            let mut slots = pool.0.borrow_mut();
            if slots.len() < 15 {
                slots.push(value.clone());
            }
            value
        });
        use_buffer(&mut spare.borrow_mut())
    }

    /// Read through the current scope's layout cache. Returns `None` outside
    /// a scope without running `compute`. Use a private key type per widget
    /// and include **all** layout inputs except the separately compared source.
    /// A hit borrows the same rows even when alternating between documents.
    pub fn lines<K: Eq + 'static>(
        source: &str,
        key: K,
        compute: impl FnOnce() -> Vec<Line<'static>>,
    ) -> Option<Rc<[Line<'static>]>> {
        let cache = Self::resource::<LineCache<K>>()?;
        #[cfg(feature = "cache-stats")]
        let mut hit = true;
        let rows = cache.resolve(source, key, || {
            #[cfg(feature = "cache-stats")]
            {
                hit = false;
            }
            compute()
        });
        #[cfg(feature = "cache-stats")]
        Self::record(|stats| &mut stats.lines, hit);
        Some(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn scopes_restore_the_owner_and_outer_cache_on_unwind() {
        let get = || RenderCache::lines("same", 1u8, Vec::new);
        assert!(get().is_none());
        let mut outer = RenderCache::new();
        let mut inner = RenderCache::new();
        let rows = outer.scope(|| {
            let rows = get().unwrap();
            let caught = catch_unwind(AssertUnwindSafe(|| {
                inner.scope(|| {
                    assert!(!Rc::ptr_eq(&rows, &get().unwrap()));
                    panic!("interrupted render")
                })
            }));
            assert!(caught.is_err());
            assert!(Rc::ptr_eq(&rows, &get().unwrap()));
            rows
        });
        assert!(get().is_none());
        assert!(Rc::ptr_eq(&rows, &outer.scope(get).unwrap()));
        assert!(!Rc::ptr_eq(&rows, &inner.scope(get).unwrap()));
        outer.clear();
        assert!(!Rc::ptr_eq(&rows, &outer.scope(get).unwrap()));
    }

    #[test]
    fn same_type_nested_scratch_is_independent_bounded_and_reusable_after_unwind() {
        #[derive(Default)]
        struct Text(String);
        fn fill(depth: usize) {
            RenderCache::with_scratch(|line: &mut Text| {
                line.0.clear();
                line.0.push_str("value");
                if depth > 0 {
                    fill(depth - 1);
                }
                assert_eq!(line.0, "value");
            });
        }
        fn check(depth: usize) {
            RenderCache::with_scratch(|line: &mut Text| {
                if depth < 16 {
                    assert_eq!(line.0, "value");
                } else {
                    assert!(line.0.is_empty());
                }
                if depth < 19 {
                    check(depth + 1);
                }
            });
        }
        let mut cache = RenderCache::new();
        cache.scope(|| {
            fill(19);
            let caught = catch_unwind(AssertUnwindSafe(|| {
                RenderCache::with_scratch(|_: &mut Text| {
                    RenderCache::with_scratch(|_: &mut Text| panic!("interrupted"))
                });
            }));
            assert!(caught.is_err());
            check(0);
        });
        cache.clear();
        cache.scope(|| RenderCache::with_scratch(|line: &mut Text| assert!(line.0.is_empty())));
    }

    #[test]
    fn nested_composition_is_allowed_and_sources_are_compared_by_value() {
        let mut cache = RenderCache::new();
        cache.scope(|| {
            let mut text = "alpha".to_string();
            let original = RenderCache::lines(&text, 12u8, || {
                let _ = RenderCache::lines("nested", 12u8, Vec::new);
                Vec::new()
            })
            .unwrap();
            text.replace_range(.., "bravo");
            let changed = RenderCache::lines(&text, 12u8, Vec::new).unwrap();
            assert!(!Rc::ptr_eq(&original, &changed));
            let again = RenderCache::lines("alpha", 12u8, || panic!("lost entry")).unwrap();
            assert!(Rc::ptr_eq(&original, &again));
        });
    }
}
