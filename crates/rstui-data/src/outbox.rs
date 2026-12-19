//! Bounded, serializable FIFO for mutations that need to survive disconnection.
//!
//! Persist after enqueueing and before dispatch. Store another checkpoint
//! after each acknowledgment. A crash after remote acceptance but before a
//! local checkpoint can replay a mutation. Send the caller's durable key to
//! an idempotent receiver. This is an at-least-once delivery pattern.
//!
//! ```
//! use rstui_data::{JsonFile, Outbox};
//! # let dir = tempfile::tempdir()?;
//! let file = JsonFile::new(dir.path().join("outbox.json"), 1);
//! let mut pending = Outbox::new(64);
//! pending.enqueue(42_u64, "mark read").unwrap();
//! file.save(&pending)?;
//! let delivery = pending.begin().unwrap();
//! // A worker owns copies of the ID, payload and ticket.
//! let ticket = delivery.ticket;
//! assert!(pending.retry(&ticket));
//! let next = pending.begin().unwrap().ticket;
//! assert_eq!(pending.acknowledge(&next).unwrap().id, 42);
//! file.save(&pending)?;
//! # Ok::<(),rstui_data::DataError>(())
//! ```

mod durable;
pub use durable::{DeliveryReply, DeliveryRequest, DurableOutbox};

use serde::{Deserialize, Deserializer, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    hash::Hash,
    sync::Arc,
};

/// Durable fields of an ordered edit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mutation<K, T> {
    /// Idempotency key. Use the same key when retrying after a restart.
    pub id: K,
    /// Operation or change set to submit.
    pub value: T,
    /// Delivery attempts included in this snapshot.
    pub attempts: u32,
}

/// Returned if the queue cannot accept an edit. The original input is retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnqueueError<K, T> {
    /// Capacity reached.
    Full(K, T),
    /// A pending operation already has this key.
    Duplicate(K, T),
}

/// Unique identity of a single delivery attempt. Late acknowledgments
/// for earlier attempts are ignored, even when the durable ID matches.
#[derive(Debug, Clone)]
pub struct Ticket(Arc<()>);

/// A borrowed job. Clone or copy just what the worker needs.
#[derive(Debug)]
pub struct Delivery<'a, K, T> {
    /// The first unsent or unacknowledged operation.
    pub mutation: &'a Mutation<K, T>,
    /// Return with the completion message.
    pub ticket: Ticket,
}

/// A queue with at most one in-flight operation. The contents are serializable
/// as a document. Deserialization drops any in-process lease and validates
/// capacity and key uniqueness before an operation can be dispatched again.
///
/// An in-memory clone preserves the active ticket for copy-on-write saves.
/// Deserializing a document starts a new session without the old ticket.
#[derive(Clone, Debug, Serialize)]
pub struct Outbox<K, T> {
    capacity: usize,
    queue: VecDeque<Mutation<K, T>>,
    #[serde(skip)]
    active: Option<Ticket>,
}
impl<'de, K: Deserialize<'de> + Eq + Hash, T: Deserialize<'de>> Deserialize<'de> for Outbox<K, T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Saved<K, T> {
            capacity: usize,
            queue: VecDeque<Mutation<K, T>>,
        }
        let Saved { capacity, queue } = Saved::<K, T>::deserialize(deserializer)?;
        if queue.len() > capacity {
            return Err(serde::de::Error::custom("outbox capacity exceeded"));
        }
        let mut ids = HashSet::with_capacity(queue.len());
        if queue.iter().any(|job| !ids.insert(&job.id)) {
            return Err(serde::de::Error::custom("duplicate outbox ID"));
        }
        Ok(Self {
            capacity,
            queue,
            active: None,
        })
    }
}
impl<K, T> Outbox<K, T> {
    /// Empty bounded queue. Capacity zero rejects all edits.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            queue: VecDeque::new(),
            active: None,
        }
    }
    /// Number of outstanding edits including any running job.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }
    /// Whether every operation has been acknowledged or discarded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
    /// Whether one attempt is pending.
    #[must_use]
    pub fn in_flight(&self) -> bool {
        self.active.is_some()
    }
    /// Inspect pending operations in dispatch order.
    pub fn pending(&self) -> impl ExactSizeIterator<Item = &Mutation<K, T>> {
        self.queue.iter()
    }
    /// Add a unique edit. No pending edit is evicted.
    pub fn enqueue(&mut self, id: K, value: T) -> Result<(), EnqueueError<K, T>>
    where
        K: PartialEq,
    {
        let job = self.validate(id, value)?;
        self.queue.push_back(job);
        Ok(())
    }

    fn validate(&self, id: K, value: T) -> Result<Mutation<K, T>, EnqueueError<K, T>>
    where
        K: PartialEq,
    {
        if self.queue.iter().any(|job| job.id == id) {
            return Err(EnqueueError::Duplicate(id, value));
        }
        if self.len() >= self.capacity {
            return Err(EnqueueError::Full(id, value));
        }
        Ok(Mutation {
            id,
            value,
            attempts: 0,
        })
    }

    /// Lease the oldest operation. Returns none while busy or empty.
    pub fn begin(&mut self) -> Option<Delivery<'_, K, T>> {
        if self.in_flight() {
            return None;
        }
        let job = self.queue.front_mut()?;
        job.attempts = job.attempts.saturating_add(1);
        let ticket = Ticket(Arc::new(()));
        self.active = Some(ticket.clone());
        Some(Delivery {
            mutation: job,
            ticket,
        })
    }
    /// Leave a failed operation at the front. The caller controls the retry schedule.
    pub fn retry(&mut self, ticket: &Ticket) -> bool {
        if !self.owns(ticket) {
            return false;
        }
        self.active = None;
        true
    }
    fn owns(&self, ticket: &Ticket) -> bool {
        self.active
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(&t.0, &ticket.0))
    }
    /// Commit a successful attempt, or ignore a stale completion.
    pub fn acknowledge(&mut self, ticket: &Ticket) -> Option<Mutation<K, T>> {
        self.retry(ticket).then(|| self.queue.pop_front()).flatten()
    }
    /// Explicitly discard the oldest edit after resolving a conflict.
    /// A running attempt must first complete or be released with [`Self::retry`].
    pub fn discard(&mut self) -> Option<Mutation<K, T>> {
        if self.in_flight() {
            return None;
        }
        self.queue.pop_front()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_queues_the_active_edit_again_and_rejects_late_acknowledgments() {
        let mut q = Outbox::new(2);
        q.enqueue(43, "edit").unwrap();
        assert!(matches!(
            q.enqueue(43, "dup"),
            Err(EnqueueError::Duplicate(..))
        ));
        q.enqueue(44, "delete").unwrap();
        assert!(matches!(
            q.enqueue(45, "later"),
            Err(EnqueueError::Full(..))
        ));
        let lease = q.begin().unwrap().ticket;
        assert!(q.begin().is_none());
        assert!(q.discard().is_none());
        let dir = tempfile::tempdir().unwrap();
        let store = crate::JsonFile::new(dir.path().join("queue"), 1);
        store.save(&q).unwrap();
        let mut q = store.load::<Outbox<i32, String>>().unwrap().unwrap();
        let next = q.begin().unwrap();
        assert_eq!(next.mutation.attempts, 2);
        let ticket = next.ticket;
        assert!(q.acknowledge(&lease).is_none());
        assert!(q.retry(&ticket));
        let retry = q.begin().unwrap().ticket;
        assert!(q.acknowledge(&ticket).is_none());
        assert_eq!(q.acknowledge(&retry).unwrap().id, 43);
        assert_eq!(q.discard().unwrap().id, 44);
        assert!(q.is_empty());
    }
}
