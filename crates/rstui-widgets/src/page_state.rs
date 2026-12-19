//! Page arithmetic shared by local indices and server-side pagination.

use std::{num::NonZeroUsize, ops::Range};

/// Zero-based page cursor. Unknown totals use the last server-provided
/// continuation flag. The cursor never infers a global total from one page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageState {
    index: usize,
    size: NonZeroUsize,
    total: Option<usize>,
    more: bool,
}
impl PageState {
    /// Start on the first page. Pass `None` for a server with unknown total.
    #[must_use]
    pub fn new(size: NonZeroUsize, total: Option<usize>) -> Self {
        Self {
            index: 0,
            size,
            total,
            more: false,
        }
    }
    /// Current zero-based page.
    #[must_use]
    pub fn index(self) -> usize {
        self.index
    }
    /// Maximum rows per page.
    #[must_use]
    pub fn size(self) -> usize {
        self.size.get()
    }
    /// Page count when known.
    #[must_use]
    pub fn pages(self) -> Option<usize> {
        self.total.map(|n| n.div_ceil(self.size()))
    }
    /// Offset of this page's first record.
    #[must_use]
    pub fn offset(self) -> usize {
        self.index.saturating_mul(self.size())
    }
    /// Local slice indices, clipped to the actual number of records.
    #[must_use]
    pub fn range(self, len: usize) -> Range<usize> {
        let len = self.total.map_or(len, |n| n.min(len));
        let start = self.offset().min(len);
        start..start.saturating_add(self.size()).min(len)
    }
    /// Set the total or the continuation flag returned for the current page.
    pub fn received(&mut self, total: Option<usize>, has_more: bool) {
        self.total = total;
        self.more = has_more;
        if let Some(n) = self.pages() {
            self.index = self.index.min(n.saturating_sub(1))
        }
    }
    /// Change page size while keeping the first record on the new page.
    pub fn resize(&mut self, size: NonZeroUsize) {
        self.index = self.offset() / size.get();
        self.size = size;
        self.more = false;
    }
    /// Whether another page can be requested.
    #[must_use]
    pub fn has_next(self) -> bool {
        self.pages()
            .map_or(self.more, |n| self.index.saturating_add(1) < n)
            && self.offset().checked_add(self.size()).is_some()
    }
    /// Whether backward navigation is possible.
    #[must_use]
    pub fn has_previous(self) -> bool {
        self.index != 0
    }
    /// Advance one page. An unknown total requires a new continuation
    /// flag before advancing again.
    pub fn advance(&mut self) -> bool {
        if !self.has_next() {
            return false;
        }
        self.index += 1;
        self.more = false;
        true
    }
    /// Go back one page.
    pub fn previous(&mut self) -> bool {
        if !self.has_previous() {
            return false;
        }
        self.index -= 1;
        self.more = true;
        true
    }
    /// Jump within a known total, clamping to its last page.
    pub fn go_to(&mut self, index: usize) -> bool {
        let Some(n) = self.pages() else { return false };
        let index = index.min(n.saturating_sub(1));
        if self.index == index {
            return false;
        }
        self.index = index;
        true
    }
    /// Build a page-number control for known totals.
    #[must_use]
    pub fn pagination(self) -> Option<crate::Pagination> {
        Some(crate::Pagination::new(self.index, self.pages()?))
    }
}
