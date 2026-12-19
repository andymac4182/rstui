//! Checkpointed FIFO delivery with transient retries and conflict decisions.
//!
//! Own one [`SyncQueue`] per document and transport. Call [`SyncQueue::poll`]
//! after each edit or completion and at [`SyncQueue::deadline`]. Perform each
//! [`SyncWork`] on a worker. Delivery requires an idempotent receiver that
//! recognizes the mutation's stable key even after the process restarts.

use crate::{
    DataError, DeliveryReply, DeliveryRequest, Document, DurableOutbox, EnqueueError, Mutation,
    Outbox, Retry, SaveReply, SaveRequest, SaveStatus,
};
use rstui_runtime::{Cmd, RequestId};
use serde::{Serialize, de::DeserializeOwned};
use std::{hash::Hash, time::Instant};

/// Application classification of an unsuccessful delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncFailure<E> {
    /// Retry according to the configured backoff.
    Transient(E),
    /// Reconcile the local edit with the peer's state before retrying.
    Conflict(E),
    /// The peer refused this change. Automatic retry is disabled.
    Rejected(E),
}

impl<E> SyncFailure<E> {
    /// Borrow the transport-specific explanation.
    #[must_use]
    pub fn detail(&self) -> &E {
        match self {
            Self::Transient(e) | Self::Conflict(e) | Self::Rejected(e) => e,
        }
    }
}

/// One unit of work. Return the corresponding reply to the queue.
#[must_use = "dispatch the work and return its reply"]
#[derive(Debug)]
pub enum SyncWork<K, T> {
    /// Write pending edits or a receipt to local storage.
    Save(SaveRequest<Outbox<K, T>>),
    /// Send exactly one previously checkpointed edit.
    Deliver(DeliveryRequest<K, T>),
}

/// Completion for a [`SyncWork`] job.
#[must_use = "return the reply to SyncQueue::apply"]
#[derive(Debug)]
pub enum SyncReply<R, E> {
    /// Local checkpoint result.
    Saved(SaveReply),
    /// Transport result for one delivery attempt.
    Delivered(DeliveryReply<R, SyncFailure<E>>),
}

/// Outcome of matching a [`SyncReply`] to the active queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOutcome<R> {
    /// Late, cancelled or unrelated completion.
    Obsolete,
    /// Local checkpoint advanced. There may already be newer edits.
    Saved,
    /// The receiver accepted the front edit. Checkpoint the receipt.
    Accepted(R),
    /// Check [`SyncQueue::failure`] and [`SyncQueue::deadline`].
    Failed,
}

impl<K: Serialize + Send + Sync + 'static, T: Serialize + Send + Sync + 'static> SyncWork<K, T> {
    /// Dispatch the next step on a runtime worker. The transport must
    /// use a bounded timeout and deduplicate on [`Mutation::id`].
    pub fn command<R, E, M: 'static>(
        self,
        send: impl FnOnce(&Mutation<K, T>) -> Result<R, SyncFailure<E>> + Send + 'static,
        reply: impl FnOnce(SyncReply<R, E>) -> M + Send + 'static,
    ) -> Cmd<M> {
        match self {
            Self::Save(job) => Cmd::perform(move || reply(SyncReply::Saved(job.write()))),
            Self::Deliver(job) => Cmd::perform(move || {
                let result = send(job.mutation());
                reply(SyncReply::Delivered(job.finish(result)))
            }),
        }
    }
}

/// A local write error pauses delivery independently of any peer conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointFailure {
    /// The local write failed before replacement. The caller may retry.
    Retry,
    /// Another writer won or replacement durability is uncertain. Reload and
    /// reconcile with the current file before dispatching another request.
    Reload,
}

/// Confirming a discard affects only the failed operation for which the
/// confirmation was opened. A retry or cancellation invalidates the permit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscardPermit(RequestId);

/// Single-dispatcher state for a durable queue.
///
/// The document contains edits and attempt counts. Connectivity, transport
/// errors, backoff timers and discard confirmations live only for this run.
/// A restart resumes from the last successful checkpoint.
#[derive(Debug)]
pub struct SyncQueue<K, T, E> {
    edits: DurableOutbox<K, T>,
    online: bool,
    retry: Retry,
    retries: u8,
    deadline: Option<Instant>,
    failure: Option<SyncFailure<E>>,
    checkpoint: Option<CheckpointFailure>,
    confirmation: Option<DiscardPermit>,
    receipt: bool,
}

impl<K, T, E> SyncQueue<K, T, E> {
    /// Open a queue before rendering or on a worker. A new queue starts
    /// online. Set connectivity explicitly before polling when offline.
    pub fn load(document: &Document, capacity: usize, retry: Retry) -> Result<Self, DataError>
    where
        K: DeserializeOwned + Eq + Hash,
        T: DeserializeOwned,
    {
        Ok(Self {
            edits: DurableOutbox::load(document, capacity)?,
            online: true,
            retry,
            retries: 0,
            deadline: None,
            failure: None,
            checkpoint: None,
            confirmation: None,
            receipt: false,
        })
    }

    /// Inspect ordered pending mutations without acquiring a lease.
    #[must_use]
    pub fn queue(&self) -> &Outbox<K, T> {
        self.edits.queue()
    }

    /// Whether local edits or acknowledgments still require a checkpoint.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.edits.dirty()
    }

    /// Whether a local write is in progress.
    #[must_use]
    pub fn saving(&self) -> bool {
        self.edits.saving()
    }

    /// Safe to close without losing edits or abandoning a live operation.
    #[must_use]
    pub fn can_close(&self) -> bool {
        !self.dirty() && !self.saving() && !self.queue().in_flight()
    }

    /// Whether new deliveries may start. Local saves also run offline.
    #[must_use]
    pub fn online(&self) -> bool {
        self.online
    }

    /// Pause or resume new deliveries. In-flight results still apply.
    pub fn set_online(&mut self, online: bool) {
        self.online = online;
    }

    /// Time to poll again for a transient failure. No timer is needed
    /// while offline, blocked, awaiting confirmation or already working.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        if self.online
            && self.checkpoint.is_none()
            && self.confirmation.is_none()
            && !self.edits.saving()
        {
            self.deadline
        } else {
            None
        }
    }

    /// Why the first edit is held, if any.
    #[must_use]
    pub fn failure(&self) -> Option<&SyncFailure<E>> {
        self.failure.as_ref()
    }

    /// Why local saving is paused.
    #[must_use]
    pub fn checkpoint_failure(&self) -> Option<CheckpointFailure> {
        self.checkpoint
    }

    /// A pending discard decision for the current failed edit.
    #[must_use]
    pub fn confirmation(&self) -> Option<DiscardPermit> {
        self.confirmation
    }

    fn clear_failure(&mut self) {
        self.confirmation = None;
        self.failure = None;
        self.retries = 0;
        self.deadline = None;
    }

    /// Retry a failed local write, or allow the next online poll to
    /// redeliver the failed mutation with the same idempotency key.
    pub fn retry(&mut self) -> bool {
        match self.checkpoint {
            Some(CheckpointFailure::Reload) => false,
            Some(CheckpointFailure::Retry) => {
                self.checkpoint = None;
                true
            }
            None if self.failure.is_some() && self.online => {
                self.clear_failure();
                true
            }
            None => false,
        }
    }

    /// Pause automatic retries to ask about discarding a failed mutation.
    /// The permit must accompany the later affirmative response.
    pub fn request_discard(&mut self) -> Option<DiscardPermit> {
        if self.failure.is_none() || self.checkpoint.is_some() || self.confirmation.is_some() {
            return None;
        }
        let permit = DiscardPermit(RequestId::next());
        self.confirmation = Some(permit);
        Some(permit)
    }

    /// Cancel the pending confirmation. The original retry timer resumes.
    pub fn cancel_discard(&mut self, permit: DiscardPermit) -> bool {
        if self.confirmation != Some(permit) {
            return false;
        }
        self.confirmation = None;
        true
    }
}

impl<K: Clone, T: Clone, E> SyncQueue<K, T, E> {
    /// Append an edit. It becomes deliverable after checkpointing.
    pub fn enqueue(&mut self, id: K, value: T) -> Result<(), EnqueueError<K, T>>
    where
        K: PartialEq,
    {
        self.edits.enqueue(id, value)
    }

    /// Remove the failed edit if the confirmation still matches.
    /// Poll immediately after a successful discard to save the decision.
    pub fn confirm_discard(&mut self, permit: DiscardPermit) -> Option<Mutation<K, T>> {
        if self.checkpoint.is_some() || self.confirmation != Some(permit) {
            return None;
        }
        let removed = self.edits.discard()?;
        self.receipt = true;
        self.clear_failure();
        Some(removed)
    }

    /// Release an interrupted transport. The old worker may still deliver
    /// remotely. Late replies are ignored. Pause connectivity first if needed.
    pub fn cancel_delivery(&mut self) -> bool {
        if !self.edits.cancel_delivery() {
            return false;
        }
        self.clear_failure();
        true
    }

    /// Start at most one unit of work. Prefer checkpointing receipts, then
    /// delivering a durable front item even during a burst of new edits.
    /// Waiting, offline or failed deliveries still allow local saves.
    pub fn poll(&mut self, now: Instant) -> Option<SyncWork<K, T>> {
        if self.edits.saving() || self.queue().in_flight() || self.checkpoint.is_some() {
            return None;
        }
        if self.online
            && self.edits.ready()
            && !self.receipt
            && self.confirmation.is_none()
            && (self.failure.is_none() || self.deadline.is_some_and(|d| now >= d))
        {
            if self.failure.take().is_some() {
                self.retries = self.retries.saturating_add(1);
            }
            self.deadline = None;
            return self.edits.prepare_delivery().map(SyncWork::Deliver);
        }
        let save = self.edits.prepare_save()?;
        self.receipt = false;
        Some(SyncWork::Save(save))
    }

    /// Match and apply a reply. A failed write blocks all further dispatch
    /// until an explicit retry or reload. Only transient peer errors can
    /// schedule a delivery automatically.
    pub fn apply<R>(
        &mut self,
        reply: SyncReply<R, E>,
        now: Instant,
    ) -> Result<SyncOutcome<R>, DataError> {
        match reply {
            SyncReply::Saved(saved) => match self.edits.apply_save(saved) {
                Ok(SaveStatus::Obsolete) => Ok(SyncOutcome::Obsolete),
                Ok(_) => Ok(SyncOutcome::Saved),
                Err(error) => {
                    self.receipt = true;
                    self.checkpoint = Some(match error {
                        DataError::Conflict | DataError::DirectorySync(_) => {
                            CheckpointFailure::Reload
                        }
                        _ => CheckpointFailure::Retry,
                    });
                    Err(error)
                }
            },
            SyncReply::Delivered(reply) => match self.edits.apply_delivery(reply) {
                None => Ok(SyncOutcome::Obsolete),
                Some(Ok(value)) => {
                    self.receipt = true;
                    self.clear_failure();
                    Ok(SyncOutcome::Accepted(value))
                }
                Some(Err(error)) => {
                    self.deadline = if matches!(error, SyncFailure::Transient(_)) {
                        self.retry
                            .delay(self.retries)
                            .and_then(|delay| now.checked_add(delay))
                    } else {
                        None
                    };
                    self.failure = Some(error);
                    Ok(SyncOutcome::Failed)
                }
            },
        }
    }
}
