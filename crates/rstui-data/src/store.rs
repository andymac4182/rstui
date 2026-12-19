//! Reducer-owned state with cheap version checks and derived values.
//!
//! ```
//! use rstui_data::{Selector, Store};
//! let mut messages = Store::new(vec!["Ada"]);
//! let mut count = Selector::new(|rows: &Vec<&str>| rows.len());
//! assert_eq!(*count.select(&messages).get(), 1);
//! let before = count.select(&messages).revision();
//! messages.update(|rows| rows[0] = "Grace");
//! assert!(count.select(&messages).is_current(&before));
//! ```

use crate::Subscription;
use rstui_runtime::RequestId;

/// Opaque, comparable snapshot of one store's identity and generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    identity: RequestId,
    generation: u64,
}
impl Revision {
    /// A distinct starting revision. Independent stores never compare equal.
    #[must_use]
    pub fn initial() -> Self {
        Self {
            identity: RequestId::next(),
            generation: 0,
        }
    }
    /// Number of edits in this generation of the source. For diagnostics
    /// only. Compare revisions to detect changes, since a replacement or
    /// wrap can restart this counter at zero.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    // Only comparable for revisions of the same source. A wrapped
    // generation gets a new identity in advance().
    pub(crate) fn changes_since(&self, previous: &Self) -> Option<usize> {
        if self.identity != previous.identity {
            return None;
        }
        self.generation
            .checked_sub(previous.generation)?
            .try_into()
            .ok()
    }

    pub(crate) fn advance(&mut self) {
        if let Some(next) = self.generation.checked_add(1) {
            self.generation = next
        } else {
            *self = Self::initial()
        }
    }
}

/// A single source of truth. Batch related edits in one [`Self::update`].
/// Keep the store in the app. Views read it without locks or notifications.
#[derive(Debug)]
pub struct Store<T> {
    value: T,
    revision: Revision,
}

impl<T> Store<T> {
    /// Start with a value and a distinct identity.
    #[must_use]
    pub fn new(value: T) -> Self {
        Self {
            value,
            revision: Revision::initial(),
        }
    }
    /// Borrow the latest value. Use `update` for mutations so selectors see them.
    #[must_use]
    pub fn get(&self) -> &T {
        &self.value
    }
    /// Snapshot the revision without cloning the stored value.
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.revision.clone()
    }
    /// Test whether derived state is still current.
    #[must_use]
    pub fn is_current(&self, revision: &Revision) -> bool {
        *revision == self.revision
    }
    /// Apply any number of edits, advancing the revision once.
    pub fn update<R>(&mut self, edit: impl FnOnce(&mut T) -> R) -> R {
        self.revision.advance();
        edit(&mut self.value)
    }
    /// Replace a changed value. Return whether observers need to refresh.
    pub fn set(&mut self, value: T) -> bool
    where
        T: PartialEq,
    {
        if self.value == value {
            return false;
        }
        self.update(|slot| *slot = value);
        true
    }
    /// Exchange a changed value with the caller's buffer. Equal values
    /// leave both buffers in place and preserve the current revision.
    /// This lets the next reduction reuse the outgoing allocation.
    pub fn swap_if_changed(&mut self, next: &mut T) -> bool
    where
        T: PartialEq,
    {
        if self.value == *next {
            return false;
        }
        self.update(|slot| std::mem::swap(slot, next));
        true
    }
    /// Extract the value for ownership transfer or persistence.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.value
    }
}
impl<T: Default> Default for Store<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

/// Lazily derive a value from a store. Selectors compose because the result
/// is also a store. Only changed results invalidate the next selector.
#[derive(Debug)]
pub struct Selector<U, F> {
    source: Subscription,
    selected: Option<Store<U>>,
    map: F,
}
impl<U: PartialEq, F> Selector<U, F> {
    /// Supply a projection function. Its input must depend only on the
    /// observed store or the caller must explicitly invalidate.
    #[must_use]
    pub fn new(map: F) -> Self {
        Self {
            source: Subscription::default(),
            selected: None,
            map,
        }
    }
    /// Recompute only after the source changes. Call in `update` for expensive work.
    pub fn select<T>(&mut self, store: &Store<T>) -> &Store<U>
    where
        F: FnMut(&T) -> U,
    {
        if self.source.pending(std::array::from_ref(&store.revision)) {
            let value = (self.map)(store.get());
            if let Some(out) = &mut self.selected {
                out.set(value);
            } else {
                self.selected = Some(Store::new(value));
            }
            self.source = Subscription::from_current([store.revision()]);
        }
        self.selected
            .as_ref()
            .expect("initialized from current revision")
    }
    /// Last computed value, suitable for an immutable view.
    #[must_use]
    pub fn cached(&self) -> Option<&U> {
        self.selected.as_ref().map(Store::get)
    }
    /// Inspect the revision used to compute the last result. An
    /// invalidated selector reports the input as unobserved.
    #[must_use]
    pub fn inputs(&self) -> &Subscription {
        &self.source
    }
    /// Force evaluation the next time even if the source is unchanged.
    pub fn invalidate(&mut self) {
        self.source.invalidate()
    }
}
