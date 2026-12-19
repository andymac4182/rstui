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

    /// Last successfully observed inputs. This never consumes a change.
    #[must_use]
    pub fn observed(&self) -> Option<&[Revision; N]> {
        self.seen.as_ref()
    }

    /// Preview one slot without polling the other sources or updating
    /// the cursor. Returns `None` only for an out-of-range slot.
    #[must_use]
    pub fn change(&self, index: usize, current: &Revision) -> Option<SourceChange> {
        (index < N).then(|| self.compare(index, current))
    }

    fn compare(&self, index: usize, current: &Revision) -> SourceChange {
        match self
            .seen
            .as_ref()
            .and_then(|seen| current.changes_since(&seen[index]))
        {
            None => SourceChange::Replaced,
            Some(0) => SourceChange::Unchanged,
            Some(n) => SourceChange::Updated(n),
        }
    }

    /// Consume the latest snapshot. Return one change per source when any
    /// changed. The default cursor reports all sources as replaced at first.
    pub fn poll(&mut self, revisions: [Revision; N]) -> Option<[SourceChange; N]> {
        if !self.pending(&revisions) {
            return None;
        }
        let changes = std::array::from_fn(|i| self.compare(i, &revisions[i]));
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

    /// Recompute into a reusable buffer. Only a changed result is
    /// published. Start each computation by clearing or overwriting
    /// `scratch`, which can contain the previous result. The first
    /// successful call takes its value and leaves `T::default()` behind.
    ///
    /// ```
    /// use rstui_data::{Derived, Store};
    /// let readings = Store::new([2, 7, 12]);
    /// let mut visible = Derived::default();
    /// let mut scratch = Vec::with_capacity(3);
    /// let rows = visible.refresh_into([readings.revision()], &mut scratch, |out| {
    ///     out.clear();
    ///     out.extend(readings.get().iter().copied().filter(|value| *value > 4));
    /// });
    /// assert_eq!(rows.get(), &[7, 12]);
    /// ```
    pub fn refresh_into(
        &mut self,
        revisions: [Revision; N],
        scratch: &mut T,
        derive: impl FnOnce(&mut T),
    ) -> &Store<T>
    where
        T: Default + PartialEq,
    {
        match self.try_refresh_into(revisions, scratch, |out| {
            derive(out);
            Ok::<(), std::convert::Infallible>(())
        }) {
            Ok(store) => store,
            Err(never) => match never {},
        }
    }

    /// Like [`Self::refresh_into`] with a fallible computation. On error
    /// keep the last published result and its observed inputs unchanged.
    /// A retry with the same revisions will run again. Partial work may
    /// remain in the caller's scratch buffer.
    pub fn try_refresh_into<E>(
        &mut self,
        revisions: [Revision; N],
        scratch: &mut T,
        derive: impl FnOnce(&mut T) -> Result<(), E>,
    ) -> Result<&Store<T>, E>
    where
        T: Default + PartialEq,
    {
        if self.inputs.pending(&revisions) {
            derive(scratch)?;
            if let Some(previous) = &mut self.result {
                previous.swap_if_changed(scratch);
            } else {
                self.result = Some(Store::new(std::mem::take(scratch)));
            }
            self.inputs = Subscription::from_current(revisions);
        }
        Ok(self
            .result
            .as_ref()
            .expect("computed on the first successful refresh"))
    }

    /// Borrow the cursor for the last successful computation. Inspecting
    /// these revisions does not change the next refresh.
    #[must_use]
    pub fn inputs(&self) -> &Subscription<N> {
        &self.inputs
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
