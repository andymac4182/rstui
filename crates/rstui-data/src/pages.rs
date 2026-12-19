//! Bidirectional, bounded cursor pagination. Keep pages intact and borrow
//! visible items by index without flattening the whole result after a fetch.

use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, num::NonZeroUsize, sync::Arc};

/// One server page. A missing cursor means the end of that direction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T, C> {
    /// Rows, in display order.
    pub items: Vec<T>,
    /// Cursor for fetching rows before these.
    pub previous: Option<C>,
    /// Cursor for fetching rows after these.
    pub next: Option<C>,
}

/// Which edge a request extends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Older or preceding items.
    Before,
    /// Following items.
    After,
}

/// Snapshot of one edge. A query reset or an intervening change to this
/// edge invalidates outstanding requests, even when cursor text is reused.
#[derive(Debug, Clone)]
pub struct PageRequest<C> {
    cursor: C,
    direction: Direction,
    edge: Edge,
}
impl<C> PageRequest<C> {
    /// Token to send to the provider.
    #[must_use]
    pub fn cursor(&self) -> &C {
        &self.cursor
    }
    /// Requested direction.
    #[must_use]
    pub fn direction(&self) -> Direction {
        self.direction
    }
}

/// Change to local indices after applying a page.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct PageShift {
    /// Number inserted before the old first row.
    pub prepended: usize,
    /// Number dropped from the start of the old window.
    pub removed_front: usize,
    /// Number dropped from the end of the old window.
    pub removed_back: usize,
}
impl PageShift {
    /// Restore a row index in the new window, or return `None` if evicted.
    #[must_use]
    pub fn restore(self, index: usize, old_len: usize) -> Option<usize> {
        if index >= old_len.saturating_sub(self.removed_back) {
            return None;
        }
        index
            .checked_sub(self.removed_front)?
            .checked_add(self.prepended)
    }
}

#[derive(Debug)]
struct Segment<T, C> {
    start: i128,
    page: Page<T, C>,
}

// A token belongs to one end of one window. Moving an edge invalidates
// outstanding requests without allocating a new identity for each page.
#[derive(Debug, Clone, Default)]
struct Edge {
    identity: Arc<()>,
    revision: u64,
}
impl Edge {
    fn advance(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if self.revision == 0 {
            self.identity = Arc::default();
        }
    }

    fn matches(&self, prior: &Self) -> bool {
        self.revision == prior.revision && Arc::ptr_eq(&self.identity, &prior.identity)
    }
}

/// Bounded contiguous page window with logarithmic row lookup.
/// Each nonempty extension evicts from the opposite edge when full.
/// An empty continuation only updates the cursor it was fetched from.
/// The caller supplies usable reverse cursors if evicted pages can be revisited.
#[derive(Debug)]
pub struct Pages<T, C> {
    segments: VecDeque<Segment<T, C>>,
    count: usize,
    capacity: usize,
    before: Edge,
    after: Edge,
}

impl<T, C> Pages<T, C> {
    /// Retain up to `capacity` pages.
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            segments: VecDeque::new(),
            count: 0,
            capacity: capacity.get(),
            before: Edge::default(),
            after: Edge::default(),
        }
    }
    /// Begin a new query with its first result.
    pub fn reset(&mut self, page: Page<T, C>) {
        self.clear();
        self.count = page.items.len();
        self.segments.push_back(Segment { start: 0, page });
    }
    /// Clear the query and invalidate both cursors.
    pub fn clear(&mut self) {
        self.segments.clear();
        self.count = 0;
        self.before.advance();
        self.after.advance();
    }
    /// Total retained items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.count
    }
    /// An empty first page can still have cursors.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    /// Number of retained pages.
    #[must_use]
    pub fn page_count(&self) -> usize {
        self.segments.len()
    }
    pub(crate) fn full(&self) -> bool {
        self.segments.len() == self.capacity
    }
    /// Retained pages, oldest displayed page first.
    pub fn pages(&self) -> impl DoubleEndedIterator<Item = &Page<T, C>> + ExactSizeIterator {
        self.segments.iter().map(|s| &s.page)
    }
    /// Borrow a row by its local index. Empty pages do not consume indices.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&T> {
        if index >= self.count {
            return None;
        }
        let offset = self.segments.front()?.start + index as i128;
        let end = self.segments.partition_point(|s| s.start <= offset);
        let segment = &self.segments[end - 1];
        segment.page.items.get((offset - segment.start) as usize)
    }
    fn edge(&self, direction: Direction) -> Option<&Segment<T, C>> {
        match direction {
            Direction::Before => self.segments.front(),
            Direction::After => self.segments.back(),
        }
    }
    fn token(&self, direction: Direction) -> &Edge {
        match direction {
            Direction::Before => &self.before,
            Direction::After => &self.after,
        }
    }
    /// Inspect a cursor without allocating.
    #[must_use]
    pub fn cursor(&self, direction: Direction) -> Option<&C> {
        let page = &self.edge(direction)?.page;
        match direction {
            Direction::Before => page.previous.as_ref(),
            Direction::After => page.next.as_ref(),
        }
    }
    /// Capture the cursor and current edge when starting a load.
    #[must_use]
    pub fn request(&self, direction: Direction) -> Option<PageRequest<C>>
    where
        C: Clone,
    {
        Some(PageRequest {
            cursor: self.cursor(direction)?.clone(),
            direction,
            edge: self.token(direction).clone(),
        })
    }

    /// Extend the window. Discard outdated or duplicate replies. A cursor
    /// that repeats itself in the same direction is treated as exhausted.
    pub fn apply(&mut self, request: &PageRequest<C>, mut page: Page<T, C>) -> Option<PageShift>
    where
        C: PartialEq,
    {
        if !self.token(request.direction).matches(&request.edge) {
            return None;
        }
        let mut shift = PageShift::default();
        let count = page.items.len();
        let start = match request.direction {
            Direction::Before => {
                if page.previous.as_ref() == Some(request.cursor()) {
                    page.previous = None
                }
                let old = self.segments.front_mut()?;
                self.before.advance();
                if count == 0 {
                    old.page.previous = page.previous;
                    return Some(shift);
                }
                shift.prepended = count;
                old.start - count as i128
            }
            Direction::After => {
                if page.next.as_ref() == Some(request.cursor()) {
                    page.next = None
                }
                let old = self.segments.back_mut()?;
                self.after.advance();
                if count == 0 {
                    old.page.next = page.next;
                    return Some(shift);
                }
                old.start + old.page.items.len() as i128
            }
        };
        if self.full() {
            match request.direction {
                Direction::Before => {
                    self.after.advance();
                    shift.removed_back = self.segments.pop_back()?.page.items.len()
                }
                Direction::After => {
                    self.before.advance();
                    shift.removed_front = self.segments.pop_front()?.page.items.len()
                }
            }
        }
        self.count = self.count - shift.removed_front - shift.removed_back + count;
        let new = Segment { page, start };
        match request.direction {
            Direction::Before => self.segments.push_front(new),
            Direction::After => self.segments.push_back(new),
        }
        Some(shift)
    }
}
