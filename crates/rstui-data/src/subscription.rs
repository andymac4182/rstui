//! Batched, pull-based notifications for reducers.
//!
//! Keep a cursor per subscriber. Poll at the end of a batch. Each subscriber
//! sees one notification for all changes since its previous poll, without
//! allocating an event queue or registering callbacks on the source.
//!
//! ```
//! use rstui_data::{Derived, Store, Subscription};
//! let mut names = Store::new(vec!["A", "B"]);
//! let mut limit = Store::new(3);
//! let mut visible = Derived::default();
//! let mut view = Subscription::default();
//! let result = visible.refresh([names.revision(), limit.revision()], || {
//!     names.get().len().min(*limit.get())
//! });
//! assert!(view.poll([result.revision()]).is_some());
//! limit.set(10);
//! let result = visible.refresh([names.revision(), limit.revision()], || {
//!     names.get().len().min(*limit.get())
//! });
//! // The limit changed but the number of visible names stayed the same.
//! assert!(view.poll([result.revision()]).is_none());
//! ```

use crate::{Revision, Store};

/// Per-source changes since the previous successful observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceChange {
    /// Initial observation, new source identity or a reset counter.
    Replaced,
    /// This dependency did not change.
    Unchanged,
    /// Number of revisions since the last poll of this source.
    Updated(usize),
}

/// An independent observer of an ordered set of revisions.
/// Dropping a cursor unsubscribes it. No callbacks or locks live on the sources.
#[derive(Debug, Clone)]
pub struct Subscription<const N: usize = 1> {
    seen: Option<[Revision; N]>,
}

impl<const N: usize> Default for Subscription<N> {
    fn default() -> Self {
        Self { seen: None }
    }
}

impl<const N: usize> Subscription<N> {
    /// Start observing from this snapshot, skipping the initial notification.
    #[must_use]
    pub fn from_current(revisions: [Revision; N]) -> Self {
        Self {
            seen: Some(revisions),
        }
    }

    /// Whether a poll would return a notification, without consuming it.
    #[must_use]
    pub fn pending(&self, revisions: &[Revision; N]) -> bool {
        self.seen.as_ref() != Some(revisions)
    }

    /// Consume the latest snapshot. Return one change per source when any
    /// changed. The default cursor reports all sources as replaced at first.
    pub fn poll(&mut self, revisions: [Revision; N]) -> Option<[SourceChange; N]> {
        if !self.pending(&revisions) {
            return None;
        }
        let changes = std::array::from_fn(|i| {
            match self
                .seen
                .as_ref()
                .and_then(|seen| revisions[i].changes_since(&seen[i]))
            {
                None => SourceChange::Replaced,
                Some(0) => SourceChange::Unchanged,
                Some(n) => SourceChange::Updated(n),
            }
        });
        self.seen = Some(revisions);
        Some(changes)
    }

    /// Request a full notification on the next poll.
    pub fn invalidate(&mut self) {
        self.seen = None;
    }
}

/// Memoized derived store depending on several stores or collections.
///
/// Call [`Self::refresh`] in the reducer. Include every dependency in the
/// revision array, or explicitly invalidate when an external input changes.
/// Results compare by value, so a chain stops at the first unchanged result.
#[derive(Debug)]
pub struct Derived<T, const N: usize = 1> {
    inputs: Subscription<N>,
    result: Option<Store<T>>,
}

impl<T, const N: usize> Default for Derived<T, N> {
    fn default() -> Self {
        Self {
            inputs: Subscription::default(),
            result: None,
        }
    }
}

impl<T, const N: usize> Derived<T, N> {
    /// Compute the initial result or refresh it when at least one input changes.
    pub fn refresh(&mut self, revisions: [Revision; N], derive: impl FnOnce() -> T) -> &Store<T>
    where
        T: PartialEq,
    {
        if self.inputs.pending(&revisions) {
            let next = derive();
            if let Some(previous) = &mut self.result {
                previous.set(next);
            } else {
                self.result = Some(Store::new(next));
            }
            self.inputs = Subscription::from_current(revisions);
        }
        self.result.as_ref().expect("computed on the first refresh")
    }

    /// Read the last computed value, even when invalidated.
    #[must_use]
    pub fn cached(&self) -> Option<&Store<T>> {
        self.result.as_ref()
    }

    /// Force the next refresh, for example after changing a filter function.
    pub fn invalidate(&mut self) {
        self.inputs.invalidate();
    }
}
