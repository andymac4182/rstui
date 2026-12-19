//! Background loading for a bounded cursor window.
//!
//! In `init` or `update` call [`PageLoader::load`]. When the message arrives,
//! pass it to [`PageLoader::apply`]. A refresh keeps the current window visible
//! until it succeeds. Call [`PageLoader::clear`] first when switching queries.
//!
//! ```
//! use rstui_data::{PageLoader, PageTarget, Page, PageChange};
//! let mut history = PageLoader::<u32, u32, String>::new(3.try_into().unwrap());
//! history.reset(Page { items: vec![3,4], previous: Some(2), next: None });
//! let job = history.request(PageTarget::Before).unwrap();
//! assert_eq!(job.cursor(), Some(&2));
//! assert!(history.request(PageTarget::Before).is_none());
//! let reply = job.finish(Ok(Page { items: vec![1,2], previous: None, next: Some(3) }));
//! let PageChange::Extended(shift) = history.apply(reply) else { panic!() };
//! assert_eq!(shift.restore(0, 2), Some(2));
//! assert_eq!(history.pages().get(2), Some(&3));
//! ```

use crate::{
    CachePolicy, Cancellation, DataError, Fetch, Page, Pages, Reply, Request, ResourceCache,
    pages::{Direction, PageRequest, PageShift},
};
use rstui_runtime::Cmd;
use std::{num::NonZeroUsize, time::Instant};

/// Which part of the result set to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageTarget {
    /// Start at the provider's initial page, replacing the window on success.
    First,
    /// Fetch the previous cursor.
    Before,
    /// Fetch the next cursor.
    After,
}

/// Outcome of [`PageLoader::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageChange {
    /// A different job owns this location now.
    Ignored,
    /// A new initial page replaced the window.
    Reset,
    /// An edge was added. Restore the viewport with the returned shift.
    Extended(PageShift),
    /// The current rows remain usable. See [`PageLoader::error`].
    Failed(PageTarget),
}

type Loaded<T, C> = (Option<PageRequest<C>>, Page<T, C>);

/// A page fetch for a caller-supplied executor.
#[must_use = "complete this job or cancel its target"]
#[derive(Debug)]
pub struct PageJob<C> {
    request: Request<PageTarget>,
    edge: Option<PageRequest<C>>,
}

/// Completion message including the request identity and the original edge.
#[must_use = "return this result to the original page loader"]
#[derive(Debug)]
pub struct PageReply<T, C, E = DataError>(Reply<PageTarget, Loaded<T, C>, E>);

impl<C> PageJob<C> {
    /// Which direction is being fetched.
    #[must_use]
    pub fn target(&self) -> PageTarget {
        *self.request.key()
    }

    /// The provider's cursor. An initial page has no cursor.
    #[must_use]
    pub fn cursor(&self) -> Option<&C> {
        self.edge.as_ref().map(PageRequest::cursor)
    }

    /// Use between chunks to stop work made obsolete by navigation.
    #[must_use]
    pub fn cancellation(&self) -> &Cancellation {
        self.request.cancellation()
    }

    /// Wrap an externally obtained page or error in the original ticket.
    pub fn finish<T, E>(self, value: Result<Page<T, C>, E>) -> PageReply<T, C, E> {
        PageReply(self.request.finish(value.map(|page| (self.edge, page))))
    }
}

/// At most one active request per edge, with independent errors. The page
/// count limits storage. Providers should also cap the size of each page.
#[derive(Debug)]
pub struct PageLoader<T, C, E = DataError> {
    window: Pages<T, C>,
    loads: ResourceCache<PageTarget, Loaded<T, C>, E>,
}
impl<T, C, E> PageLoader<T, C, E> {
    /// Create an empty window with a fixed page limit.
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            window: Pages::new(capacity),
            loads: ResourceCache::new(CachePolicy {
                capacity: 3,
                ..CachePolicy::default()
            }),
        }
    }

    /// The retained window. Look up rows by index without flattening it.
    #[must_use]
    pub fn pages(&self) -> &Pages<T, C> {
        &self.window
    }

    /// Seed from a local copy, invalidating all earlier work.
    pub fn reset(&mut self, page: Page<T, C>) {
        self.loads.clear();
        self.window.reset(page);
    }

    /// Forget the query, its rows, pending work and errors.
    pub fn clear(&mut self) {
        self.loads.clear();
        self.window.clear();
    }

    /// Whether a fetch is already in flight.
    #[must_use]
    pub fn loading(&self, target: PageTarget) -> bool {
        self.loads.read(&target, Instant::now()).pending
    }

    /// Last error on this edge. Starting a retry clears it.
    #[must_use]
    pub fn error(&self, target: PageTarget) -> Option<&E> {
        self.loads.read(&target, Instant::now()).error
    }

    /// Cancel a pending fetch and ignore late responses.
    pub fn cancel(&mut self, target: PageTarget) -> bool {
        self.loads.cancel(&target)
    }
}

impl<T, C: Clone, E> PageLoader<T, C, E> {
    /// Request the first page or a continuation. Duplicate, exhausted and
    /// superseded edges produce no job. Refresh cancels both continuations.
    pub fn request(&mut self, target: PageTarget) -> Option<PageJob<C>> {
        use PageTarget::*;
        if self.loading(First) || self.loading(target) {
            return None;
        }
        let edge = match target {
            First => {
                self.loads.clear();
                None
            }
            Before => Some(self.window.request(Direction::Before)?),
            After => Some(self.window.request(Direction::After)?),
        };
        let request = self
            .loads
            .request(target, Instant::now(), Fetch::Refresh)
            .expect("three slots for three page targets")?;
        Some(PageJob { request, edge })
    }

    /// Run a load on the command executor. A skipped request returns
    /// [`Cmd::none`]. The worker receives the cursor and a cancellation token.
    pub fn load<M: 'static>(
        &mut self,
        target: PageTarget,
        work: impl FnOnce(Option<&C>, &Cancellation) -> Result<Page<T, C>, E> + Send + 'static,
        message: impl FnOnce(PageReply<T, C, E>) -> M + Send + 'static,
    ) -> Cmd<M>
    where
        T: Send + 'static,
        C: Send + 'static,
        E: Send + 'static,
    {
        let Some(PageJob { request, edge }) = self.request(target) else {
            return Cmd::none();
        };
        request.perform(
            move |_, token| {
                let page = work(edge.as_ref().map(PageRequest::cursor), token)?;
                Ok((edge, page))
            },
            move |reply| message(PageReply(reply)),
        )
    }
}

impl<T, C: PartialEq, E> PageLoader<T, C, E> {
    /// Move accepted rows into the window without cloning any items.
    pub fn apply(&mut self, reply: PageReply<T, C, E>) -> PageChange {
        use PageTarget::*;
        let key = *reply.0.key();
        if !self.loads.apply(reply.0, Instant::now()) {
            return PageChange::Ignored;
        }
        let Some((edge, page)) = self.loads.take(&key) else {
            return PageChange::Failed(key);
        };
        let Some(edge) = edge else {
            self.reset(page);
            return PageChange::Reset;
        };
        let evict = !page.items.is_empty() && self.window.full();
        let Some(shift) = self.window.apply(&edge, page) else {
            return PageChange::Ignored;
        };
        if evict {
            // The old opposite cursor ceased to belong to this window,
            // even if an empty page was evicted or the cursor text repeats.
            self.loads
                .remove(&if key == Before { After } else { Before });
        }
        PageChange::Extended(shift)
    }
}
