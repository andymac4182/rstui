//! Bounded delivery of live data from worker threads to a reducer.
//!
//! Use [`SyncSender::send`] on a producer that can wait for capacity or
//! [`SyncSender::try_send`] to implement an explicit overload policy. Drain
//! one budget per tick. A busy producer then cannot keep the reducer in a
//! loop forever. Close by dropping the receiver before joining a producer.
//!
//! ```
//! use rstui_data::{Change, Collection, Feed, FeedState};
//! let (tx, mut feed) = Feed::channel(1024.try_into().unwrap());
//! tx.try_send(Change::Upsert(7, "inbox")).unwrap();
//! drop(tx);
//! let mut rows = Collection::default();
//! let result = feed.apply_to(&mut rows, 64);
//! assert_eq!(result.count, 1);
//! assert_eq!(result.state, FeedState::Closed);
//! assert_eq!(rows.get(&7), Some(&"inbox"));
//! ```

use crate::{Change, Collection};
use std::{
    hash::Hash,
    num::NonZeroUsize,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
};

/// Why a drain stopped. A limit does not imply that another item is waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedState {
    /// No item is currently available.
    Idle,
    /// All producers have gone away and every queued item has been delivered.
    Closed,
    /// The reducer exhausted this tick's work budget.
    Limit,
}

/// Summary of one nonblocking drain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drained {
    /// Number of updates delivered in this call.
    pub count: usize,
    /// Whether to keep polling.
    pub state: FeedState,
}

/// One consumer and any number of producers. The channel reserves its
/// bounded queue once. No temporary vectors are created while draining.
#[derive(Debug)]
pub struct Feed<T> {
    rx: Receiver<T>,
    closed: bool,
}

impl<T> Feed<T> {
    /// Create a bounded FIFO. Clone the sender for additional producers.
    #[must_use]
    pub fn channel(capacity: NonZeroUsize) -> (SyncSender<T>, Self) {
        let (tx, rx) = mpsc::sync_channel(capacity.get());
        (tx, Self { rx, closed: false })
    }

    /// True after a drain has observed the end of the stream.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Consume at most `limit` items without waiting for more. A zero budget
    /// consumes nothing. The callback should do only bounded work in the
    /// reducer. Reproject views once after the entire batch.
    pub fn drain(&mut self, limit: usize, mut apply: impl FnMut(T)) -> Drained {
        if self.closed {
            return Drained {
                count: 0,
                state: FeedState::Closed,
            };
        }
        for count in 0..limit {
            match self.rx.try_recv() {
                Ok(update) => apply(update),
                Err(TryRecvError::Empty) => {
                    return Drained {
                        count,
                        state: FeedState::Idle,
                    };
                }
                Err(TryRecvError::Disconnected) => {
                    self.closed = true;
                    return Drained {
                        count,
                        state: FeedState::Closed,
                    };
                }
            }
        }
        Drained {
            count: limit,
            state: FeedState::Limit,
        }
    }
}

impl<K: Clone + Eq + Hash, V> Feed<Change<K, V>> {
    /// Apply an ordered batch of changes directly to a collection.
    pub fn apply_to(&mut self, rows: &mut Collection<K, V>, limit: usize) -> Drained {
        self.drain(limit, |update| rows.apply([update]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::TrySendError;

    #[test]
    fn full_channel_returns_input_then_drains_in_order() {
        let (tx, mut feed) = Feed::channel(2.try_into().unwrap());
        let mut seen = Vec::new();
        assert_eq!(feed.drain(4, |_| unreachable!()).state, FeedState::Idle);
        tx.send(1).unwrap();
        tx.send(2).unwrap();
        assert_eq!(tx.try_send(3), Err(TrySendError::Full(3)));
        assert_eq!(feed.drain(0, |_| unreachable!()).state, FeedState::Limit);
        assert_eq!(
            feed.drain(1, |v| seen.push(v)),
            Drained {
                count: 1,
                state: FeedState::Limit
            }
        );
        tx.send(3).unwrap();
        drop(tx);
        assert_eq!(
            feed.drain(8, |v| seen.push(v)),
            Drained {
                count: 2,
                state: FeedState::Closed
            }
        );
        assert_eq!(seen, [1, 2, 3]);
        assert!(feed.closed());
        assert_eq!(feed.drain(0, |_| unreachable!()).state, FeedState::Closed);
    }

    #[test]
    fn close_unblocks_a_waiting_producer() {
        let (tx, feed) = Feed::channel(1.try_into().unwrap());
        tx.send(42).unwrap();
        let write = std::thread::spawn(move || tx.send(43));
        drop(feed);
        assert_eq!(write.join().unwrap().unwrap_err().0, 43);
    }

    #[test]
    fn changes_can_span_frames_and_producers() {
        let (one, mut feed) = Feed::channel(8.try_into().unwrap());
        let two = one.clone();
        one.send(Change::Upsert(1, "first")).unwrap();
        two.send(Change::Upsert(2, "second")).unwrap();
        two.send(Change::Move(2, 0)).unwrap();
        drop(one);
        let mut rows = Collection::default();
        assert_eq!(feed.apply_to(&mut rows, 3).count, 3);
        assert_eq!(rows.rows(), &[(2, "second"), (1, "first")]);
        two.send(Change::Upsert(1, "updated")).unwrap();
        two.send(Change::Remove(2)).unwrap();
        assert_eq!(feed.apply_to(&mut rows, 3).state, FeedState::Idle);
        assert_eq!(rows.rows(), &[(1, "updated")]);
    }
}
