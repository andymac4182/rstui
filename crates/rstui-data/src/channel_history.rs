//! Independent bounded histories for dense channel IDs.
//!
//! Reserve the value pool once, then append in arrival order. A first
//! message in every channel touches a contiguous group of values instead
//! of the first page of thousands of separate allocations. Once a ring
//! is full its next push replaces the oldest value in place.

use std::ops::Index;

#[derive(Debug, Default, Clone, Copy)]
struct Head {
    next: usize,
    len: usize,
}

/// A fixed number of channels, each with its own limit and eviction
/// order. Channel IDs are zero-based. Map external keys to indices once.
///
/// The store reserves all slots at construction. Appending, evicting,
/// clearing and reading never allocate on behalf of the store. Values
/// can own memory and run their own destructors. A slot stays assigned
/// to its channel after a pop and can be refilled on a later lap.
///
/// ```
/// use rstui_data::ChannelHistory;
/// let mut rooms = ChannelHistory::new(10_000, 2);
/// rooms.push(3, "one");
/// rooms.push(7, "independent");
/// rooms.push(3, "two");
/// assert_eq!(rooms.push(3, "three"), Some("one"));
/// assert!(rooms.channel(3).iter().copied().eq(["two", "three"]));
/// assert_eq!(rooms.channel(7).back(), Some(&"independent"));
/// ```
#[derive(Debug)]
pub struct ChannelHistory<T> {
    heads: Vec<Head>,
    limit: usize,
    // Slot numbers start at one. Adjacent channels share an index page
    // for their nth posts, even if their history capacity is large.
    slots: Vec<u32>,
    values: Vec<Option<T>>,
}

impl<T> ChannelHistory<T> {
    /// Reserve `channels * per_channel` slots. The first message in a
    /// slot initializes its value. No default or clone is required of T.
    ///
    /// # Panics
    ///
    /// Panics for a zero per-channel limit or more than `u32::MAX` slots.
    #[must_use]
    pub fn new(channels: usize, per_channel: usize) -> Self {
        assert!(per_channel != 0, "empty channel capacity");
        let slots = channels
            .checked_mul(per_channel)
            .filter(|&n| u32::try_from(n).is_ok())
            .expect("too many channel history slots");
        Self {
            heads: vec![Head::default(); channels],
            limit: per_channel,
            slots: vec![0; slots],
            values: Vec::with_capacity(slots),
        }
    }

    /// Number of addressable channels.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.heads.len()
    }

    /// Maximum number of entries retained independently in each channel.
    #[must_use]
    pub fn per_channel(&self) -> usize {
        self.limit
    }

    /// Append to one channel. Returns its evicted value when full.
    ///
    /// # Panics
    ///
    /// Panics if `id >= self.channels()`.
    // Let callers that discard the evicted entry avoid copying a
    // potentially large T into a return slot.
    #[inline(always)]
    pub fn push(&mut self, id: usize, value: T) -> Option<T> {
        let stride = self.heads.len();
        let head = &mut self.heads[id];
        let slot = &mut self.slots[head.next * stride + id];
        head.next += 1;
        if head.next == self.limit {
            head.next = 0;
        }
        head.len = self.limit.min(head.len + 1);
        if *slot == 0 {
            self.values.push(Some(value));
            *slot = self.values.len() as u32;
            None
        } else {
            self.values[*slot as usize - 1].replace(value)
        }
    }

    /// Remove the oldest entry in this channel.
    ///
    /// # Panics
    ///
    /// Panics if `id >= self.channels()`.
    pub fn pop_front(&mut self, id: usize) -> Option<T> {
        let index = self.channel(id).index_of(0)?;
        self.heads[id].len -= 1;
        self.values[index].take()
    }

    /// Discard one channel's entries while retaining its storage.
    ///
    /// # Panics
    ///
    /// Panics if `id >= self.channels()`.
    pub fn clear_channel(&mut self, id: usize) {
        while self.pop_front(id).is_some() {}
    }

    /// Empty all channels and reset assignment order, keeping capacity.
    pub fn clear(&mut self) {
        self.heads.fill(Head::default());
        self.slots.fill(0);
        self.values.clear();
    }

    /// Borrow a channel's entries in chronological order.
    ///
    /// # Panics
    ///
    /// Panics if `id >= self.channels()`.
    #[must_use]
    pub fn channel(&self, id: usize) -> ChannelEntries<'_, T> {
        let head = self.heads[id];
        let start = head
            .next
            .checked_sub(head.len)
            .unwrap_or_else(|| self.limit - (head.len - head.next));
        ChannelEntries {
            pool: self,
            id,
            start,
            len: head.len,
        }
    }
}

/// A borrowed window. Index zero is the oldest retained item. Iterating
/// a subrange with `iter().skip(start).take(count)` visits only that range.
#[derive(Debug)]
pub struct ChannelEntries<'a, T> {
    pool: &'a ChannelHistory<T>,
    id: usize,
    start: usize,
    len: usize,
}

impl<'a, T> ChannelEntries<'a, T> {
    /// Count of messages currently retained in this channel.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// True when this channel contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn index_of(&self, index: usize) -> Option<usize> {
        if index >= self.len {
            return None;
        }
        let tail = self.pool.limit - self.start;
        let row = if index >= tail {
            index - tail
        } else {
            self.start + index
        };
        Some(self.pool.slots[row * self.pool.heads.len() + self.id] as usize - 1)
    }

    /// Entry at this zero-based position, if present.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&'a T> {
        self.pool.values[self.index_of(index)?].as_ref()
    }

    /// Oldest retained entry.
    #[must_use]
    pub fn front(&self) -> Option<&'a T> {
        self.get(0)
    }

    /// Most recent entry.
    #[must_use]
    pub fn back(&self) -> Option<&'a T> {
        self.get(self.len.checked_sub(1)?)
    }

    /// Walk the history from the oldest entry or use `.rev()` for
    /// newest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &'a T> + ExactSizeIterator + '_ {
        (0..self.len).map(|i| self.get(i).expect("occupied history slot"))
    }
}

impl<T> Index<usize> for ChannelEntries<'_, T> {
    type Output = T;

    fn index(&self, i: usize) -> &Self::Output {
        self.get(i).expect("channel entry out of bounds")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn independent_rings_match_deques_after_wrap_pop_and_clear() {
        for limit in [1, 2, 5, 8, 31] {
            let mut histories = ChannelHistory::new(37, limit);
            let mut oracle = vec![VecDeque::new(); histories.channels()];
            let base = histories.values.as_ptr();
            let mut state = 7u32;
            for n in 0..30_000 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let id = state as usize % oracle.len();
                if n % 10_001 == 0 {
                    histories.clear();
                    oracle.iter_mut().for_each(VecDeque::clear);
                }
                let room = &mut oracle[id];
                match state >> 27 {
                    0 => {
                        histories.clear_channel(id);
                        room.clear();
                    }
                    1..=4 => assert_eq!(histories.pop_front(id), room.pop_front()),
                    _ => {
                        let evicted = (room.len() == limit).then(|| room.pop_front().unwrap());
                        assert_eq!(histories.push(id, n), evicted);
                        room.push_back(n);
                    }
                }
                let entries = histories.channel(id);
                assert_eq!(entries.is_empty(), room.is_empty());
                assert_eq!(entries.len(), room.len());
                assert_eq!(entries.front(), room.front());
                assert_eq!(entries.back(), room.back());
                assert_eq!(entries.get(room.len()), None);
                assert_eq!(entries.get(usize::MAX), None);
                assert!(
                    entries
                        .iter()
                        .skip(2)
                        .take(3)
                        .eq(room.iter().skip(2).take(3))
                );
                assert!(entries.iter().rev().eq(room.iter().rev()));
                assert_eq!(histories.values.as_ptr(), base);
            }
            for (id, room) in oracle.iter().enumerate() {
                assert!(histories.channel(id).iter().eq(room));
            }
            assert!(histories.values.len() <= oracle.len() * limit);
        }
    }

    #[test]
    fn non_clone_values_are_released_once_and_other_channels_stay_readable() {
        use std::cell::Cell;
        struct Mark<'a>(&'a Cell<usize>);
        impl Drop for Mark<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let drops = Cell::new(0);
        let mut histories = ChannelHistory::new(2, 1);
        histories.push(0, Mark(&drops));
        histories.push(1, Mark(&drops));
        let evicted = histories.push(0, Mark(&drops));
        assert_eq!(drops.get(), 0);
        histories.clear_channel(0);
        assert_eq!(drops.get(), 1);
        assert_eq!(histories.channel(1).len(), 1);
        drop(evicted);
        histories.push(0, Mark(&drops));
        assert_eq!(drops.get(), 2);
        histories.clear();
        assert_eq!(drops.get(), 4);
        histories.push(1, Mark(&drops));
        drop(histories);
        assert_eq!(drops.get(), 5);
    }

    #[test]
    #[should_panic(expected = "too many channel history slots")]
    fn rejects_an_overflow_before_allocation() {
        let _ = ChannelHistory::<usize>::new(usize::MAX, 2);
    }

    #[test]
    #[should_panic(expected = "empty channel capacity")]
    fn rejects_zero_capacity() {
        let _ = ChannelHistory::<usize>::new(4, 0);
    }
}
