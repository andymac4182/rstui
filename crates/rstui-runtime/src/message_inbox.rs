//! Fixed-capacity delivery into the asynchronous app loop.

use std::{
    collections::VecDeque,
    num::NonZeroUsize,
    sync::{
        Arc, Mutex,
        mpsc::{SendError, TryRecvError, TrySendError},
    },
};
use tokio::sync::{Notify, Semaphore, SemaphorePermit, TryAcquireError};

struct Queue<M> {
    entries: Mutex<VecDeque<M>>,
    slots: Semaphore,
    ready: Notify,
    capacity: usize,
}

// Only producers share this handle. Dropping the last one wakes a waiting
// receiver even if no message was ever sent. Using Arc's destructor avoids
// guessing which concurrent drop is last via a strong-count snapshot.
struct Producers<M> {
    queue: Arc<Queue<M>>,
}

impl<M> Drop for Producers<M> {
    fn drop(&mut self) {
        self.queue.slots.close();
        self.queue.ready.notify_one();
    }
}

/// A cloneable handle for sending application messages from tasks or threads.
/// Use [`MessageInbox::channel`] to create one. The receiver owns the decision
/// to close. A failed send returns the original message.
pub struct MessageSender<M>(Arc<Producers<M>>);

impl<M> Clone for MessageSender<M> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<M> MessageSender<M> {
    /// Wait asynchronously for space without dropping or replacing any
    /// older messages. Closing the receiver wakes waiting producers.
    /// Cancelling this future before completion does not enqueue a message
    /// and drops the owned argument.
    pub async fn send(&self, message: M) -> Result<(), SendError<M>> {
        let queue = &self.0.queue;
        match queue.slots.acquire().await {
            Ok(permit) => queue.push(permit, message),
            Err(_) => Err(SendError(message)),
        }
    }

    /// Attempt delivery without waiting for capacity. A producer can
    /// retain a full queue's rejected message, batch it, or use [`Self::send`].
    pub fn try_send(&self, message: M) -> Result<(), TrySendError<M>> {
        let queue = &self.0.queue;
        match queue.slots.try_acquire() {
            Ok(permit) => queue.push(permit, message).map_err(TrySendError::from),
            Err(TryAcquireError::Closed) => Err(TrySendError::Disconnected(message)),
            Err(TryAcquireError::NoPermits) => Err(TrySendError::Full(message)),
        }
    }

    /// Submit a fixed-size group in one queue operation. Each element
    /// still counts as one message and is delivered individually, in
    /// order, without another sender interleaving inside the group.
    ///
    /// Returns the entire array on failure. A group that cannot fit,
    /// including a group larger than the queue capacity or the
    /// semaphore limit of `u32::MAX` per reservation, returns
    /// [`TrySendError::Full`]. Retry with fewer messages when appropriate.
    /// An empty array is a no-op on an open queue.
    pub fn try_send_batch<const N: usize>(
        &self,
        messages: [M; N],
    ) -> Result<(), TrySendError<[M; N]>> {
        let queue = &self.0.queue;
        let Some(count) = u32::try_from(N)
            .ok()
            .filter(|_| N > 0 && N <= queue.capacity)
        else {
            return if self.is_closed() {
                Err(TrySendError::Disconnected(messages))
            } else if N == 0 {
                Ok(())
            } else {
                Err(TrySendError::Full(messages))
            };
        };
        match queue.slots.try_acquire_many(count) {
            Ok(permit) => queue
                .publish(permit, messages, |entries, batch| entries.extend(batch))
                .map_err(TrySendError::from),
            Err(TryAcquireError::Closed) => Err(TrySendError::Disconnected(messages)),
            Err(TryAcquireError::NoPermits) => Err(TrySendError::Full(messages)),
        }
    }

    /// Whether the receiver has closed or been dropped.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.queue.slots.is_closed()
    }
}

impl<M> Queue<M> {
    // Never wake another task or drop a user value under the mutex.
    fn push(&self, permit: SemaphorePermit<'_>, message: M) -> Result<(), SendError<M>> {
        self.publish(permit, message, VecDeque::push_back)
    }

    fn publish<T>(
        &self,
        permit: SemaphorePermit<'_>,
        value: T,
        append: impl FnOnce(&mut VecDeque<M>, T),
    ) -> Result<(), SendError<T>> {
        let signal = {
            let mut entries = self.entries.lock().unwrap();
            // The receiver may have closed while the producer held its permit.
            if self.slots.is_closed() {
                return Err(SendError(value));
            }
            let empty = entries.is_empty();
            // Only internal insertion of owned elements under this lock.
            // The permits guarantee enough space without growing the deque.
            append(&mut entries, value);
            // Each enqueued message holds a slot until the receiver pops it.
            permit.forget();
            empty
        };
        if signal {
            self.ready.notify_one();
        }
        Ok(())
    }
}

/// A bounded, single-consumer FIFO for the app's [`Message`](crate::App::Message)
/// type. Deliver live data directly to the reducer, even when the application
/// has no clock tick. The full queue applies backpressure to producers.
///
/// The buffer is reserved at construction. Enqueuing and removing messages
/// reuse it. Payload construction and spawning tasks are separate costs.
/// Multiple producers are ordered by insertion. Use a single producer or
/// sequence numbers when source ordering matters.
///
/// ```
/// use rstui_runtime::MessageInbox;
/// use std::{num::NonZeroUsize, sync::mpsc::TrySendError};
/// let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(1).unwrap());
/// tx.try_send(7).unwrap();
/// assert_eq!(tx.try_send(8), Err(TrySendError::Full(8)));
/// assert_eq!(inbox.try_recv(), Ok(7));
/// ```
pub struct MessageInbox<M>(Arc<Queue<M>>);

impl<M> MessageInbox<M> {
    /// Reserve space for the given number of messages.
    ///
    /// # Panics
    ///
    /// Panics if capacity exceeds Tokio's semaphore limit or the buffer
    /// cannot be represented on this platform.
    #[must_use]
    pub fn channel(capacity: NonZeroUsize) -> (MessageSender<M>, Self) {
        let capacity = capacity.get();
        let queue = Arc::new(Queue {
            slots: Semaphore::new(capacity),
            entries: Mutex::new(VecDeque::new()),
            ready: Notify::new(),
            capacity,
        });
        // macOS can allocate backing storage on the first lock of each
        // mutex. Reserve the ring and exercise the permit return path as
        // part of setup so the first filled batch can reuse both.
        queue.entries.lock().unwrap().reserve_exact(capacity);
        drop(queue.slots.try_acquire().expect("positive capacity"));
        // The first empty receive also locks Notify's waiter list. Register
        // and cancel a waiter before publishing either end. This leaves no
        // stored permit or waker for the first real receive.
        {
            let mut waiting = std::pin::pin!(queue.ready.notified());
            waiting.as_mut().enable();
        }
        let tx = MessageSender(Arc::new(Producers {
            queue: Arc::clone(&queue),
        }));
        (tx, Self(queue))
    }

    /// Maximum number of queued messages.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.0.capacity
    }

    /// Current queue depth, excluding in-flight sends.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.entries.lock().unwrap().len()
    }

    /// Whether there are no pending messages.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether no further messages can arrive. Buffered messages can still
    /// be read after this returns true.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.slots.is_closed()
    }

    /// Stop accepting new messages and wake blocked producers. Retain
    /// queued messages for the consumer to drain before shutdown.
    pub fn close(&mut self) {
        self.0.slots.close();
    }

    /// Take the oldest message, distinguishing an idle queue from a closed,
    /// fully drained one.
    pub fn try_recv(&mut self) -> Result<M, TryRecvError> {
        let item = {
            let mut entries = self.0.entries.lock().unwrap();
            match entries.pop_front() {
                Some(message) => message,
                None if self.is_closed() => return Err(TryRecvError::Disconnected),
                None => return Err(TryRecvError::Empty),
            }
        };
        self.0.slots.add_permits(1);
        Ok(item)
    }

    // Wait for data without releasing queue capacity. The driver is the
    // only receiver, so a buffered message remains available until its
    // next pop, even if the sender disconnects while output is blocked.
    pub(crate) async fn readable(&self) -> bool {
        loop {
            {
                let entries = self.0.entries.lock().unwrap();
                if !entries.is_empty() {
                    return true;
                }
                if self.is_closed() {
                    return false;
                }
            }
            self.0.ready.notified().await;
        }
    }

    /// Wait for a message or the end of the stream. Safe to cancel in
    /// `select!`. Dropping a pending receive leaves the next message queued.
    pub async fn recv(&mut self) -> Option<M> {
        loop {
            match self.try_recv() {
                Ok(message) => return Some(message),
                Err(TryRecvError::Disconnected) => return None,
                // One logical receiver. notify_one stores a permit even
                // between the empty check and the first poll of notified().
                Err(TryRecvError::Empty) => self.0.ready.notified().await,
            }
        }
    }
}

impl<M> Drop for MessageInbox<M> {
    fn drop(&mut self) {
        self.close();
        // Senders may live on. Release queued data, including messages
        // that themselves contain a sender, after unlocking.
        let pending = std::mem::take(&mut *self.0.entries.lock().unwrap());
        drop(pending);
    }
}
