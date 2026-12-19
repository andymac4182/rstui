use super::{EnqueueError, Mutation, Outbox, Ticket};
use crate::{DataError, Document, Persisted, SaveReply, SaveRequest, SaveStatus};
use rstui_runtime::Cmd;
use serde::{Serialize, de::DeserializeOwned};
use std::hash::Hash;

/// An ordered offline queue with a checkpoint before delivery.
///
/// Enqueue in the reducer. Use [`Self::save`] to request a local checkpoint
/// and apply its result with [`Self::apply_save`]. On startup, reconnect or
/// successful save, call [`Self::deliver`] and feed the result to
/// [`Self::apply_delivery`]. Save again after each acknowledgment and before
/// quitting. A saved prefix remains eligible while new edits arrive.
///
/// Each pending ID must identify the same logical action across retries and
/// restarts. Deliver to an idempotent receiver. A crash between remote
/// acceptance and the next local checkpoint can replay an edit. Run one
/// dispatcher per queue. A revision conflict requires a reload and explicit
/// reconciliation. An in-process ticket rejects late replies.
///
/// ```
/// use rstui_data::{Document, DurableOutbox, JsonFile, SaveStatus};
/// # let dir = tempfile::tempdir()?;
/// let file = Document::json(JsonFile::new(dir.path().join("queue.json"), 1));
/// let mut edits = DurableOutbox::load(&file, 128)?;
/// edits.enqueue(42_u64, "archive".to_string()).unwrap();
/// assert!(!edits.ready());
/// let saved = edits.prepare_save().unwrap().write();
/// assert_eq!(edits.apply_save(saved)?, SaveStatus::Clean);
/// let request = edits.prepare_delivery().unwrap();
/// assert_eq!(request.mutation().id, 42);
/// let reply = request.finish(Ok::<_, ()>("accepted"));
/// assert_eq!(edits.apply_delivery(reply), Some(Ok("accepted")));
/// let saved = edits.prepare_save().unwrap().write();
/// assert_eq!(edits.apply_save(saved)?, SaveStatus::Clean);
/// # Ok::<(), rstui_data::DataError>(())
/// ```
#[derive(Debug)]
pub struct DurableOutbox<K, T> {
    state: Persisted<Outbox<K, T>>,
    // Entries are only pushed at the back and popped at the front.
    // Removing an edit shortens both prefixes, including when a snapshot
    // covering that edit is still on its way to disk.
    confirmed: usize,
    writing: usize,
}

/// A checkpointed edit for an external executor.
#[derive(Debug)]
#[must_use = "return the delivery reply to the queue"]
pub struct DeliveryRequest<K, T> {
    job: Mutation<K, T>,
    ticket: Ticket,
}

impl<K, T> DeliveryRequest<K, T> {
    /// The same ID and payload are used when an attempt is retried.
    pub fn mutation(&self) -> &Mutation<K, T> {
        &self.job
    }

    /// Associate an outcome with this specific delivery attempt.
    pub fn finish<R, E>(self, result: Result<R, E>) -> DeliveryReply<R, E> {
        DeliveryReply {
            ticket: self.ticket,
            result,
        }
    }
}

/// Feed this message to [`DurableOutbox::apply_delivery`].
#[derive(Debug)]
#[must_use = "apply the reply to the owning queue"]
pub struct DeliveryReply<R, E> {
    ticket: Ticket,
    result: Result<R, E>,
}

impl<K, T> DurableOutbox<K, T> {
    /// Open a document on a worker or before starting the app. A new queue
    /// uses `capacity`. An existing queue retains its saved capacity.
    pub fn load(document: &Document, capacity: usize) -> Result<Self, DataError>
    where
        K: DeserializeOwned + Eq + Hash,
        T: DeserializeOwned,
    {
        let state = Persisted::load(document, || Outbox::new(capacity))?;
        Ok(Self {
            confirmed: state.get().len(),
            state,
            writing: 0,
        })
    }

    /// Inspect pending edits in FIFO order, including any active attempt.
    #[must_use]
    pub fn queue(&self) -> &Outbox<K, T> {
        self.state.get()
    }

    /// Whether another checkpoint is needed before shutdown.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.state.dirty()
    }

    /// Whether a local write is in progress.
    #[must_use]
    pub fn saving(&self) -> bool {
        self.state.saving()
    }

    /// Whether the front edit is durable and available. The caller decides
    /// when the transport is online and when to retry a failed delivery.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.confirmed != 0 && !self.queue().in_flight()
    }

    /// Prepare a coalesced checkpoint for an external executor.
    pub fn prepare_save(&mut self) -> Option<SaveRequest<Outbox<K, T>>> {
        let request = self.state.prepare()?;
        self.writing = self.queue().len();
        Some(request)
    }

    /// Start a local write if dirty and idle.
    pub fn save<M: 'static>(
        &mut self,
        reply: impl FnOnce(SaveReply) -> M + Send + 'static,
    ) -> Cmd<M>
    where
        K: Serialize + Send + Sync + 'static,
        T: Serialize + Send + Sync + 'static,
    {
        match self.prepare_save() {
            Some(job) => Cmd::perform(move || reply(job.write())),
            None => Cmd::none(),
        }
    }

    /// A failed write pauses new deliveries until a successful checkpoint.
    /// A dirty result means newer edits need another write.
    pub fn apply_save(&mut self, reply: SaveReply) -> Result<SaveStatus, DataError> {
        let status = self.state.apply(reply);
        match &status {
            Ok(SaveStatus::Obsolete) => {}
            Ok(_) => self.confirmed = self.writing,
            Err(_) => self.confirmed = 0,
        }
        status
    }
}

impl<K: Clone, T: Clone> DurableOutbox<K, T> {
    /// Append an edit without evicting pending work or dirtying the queue
    /// on rejection. Call [`Self::save`] to make it eligible for delivery.
    pub fn enqueue(&mut self, id: K, value: T) -> Result<(), EnqueueError<K, T>>
    where
        K: PartialEq,
    {
        let job = self.queue().validate(id, value)?;
        self.state.update(|q| q.queue.push_back(job));
        Ok(())
    }

    /// Start at most one delivery. Pending data stays in the document until
    /// the receiver acknowledges it and a new checkpoint succeeds.
    pub fn prepare_delivery(&mut self) -> Option<DeliveryRequest<K, T>> {
        if !self.ready() {
            return None;
        }
        self.state.update(|q| {
            let delivery = q.begin()?;
            Some(DeliveryRequest {
                job: delivery.mutation.clone(),
                ticket: delivery.ticket,
            })
        })
    }

    /// Send the first checkpointed edit on a worker, or return an empty
    /// command. Use a bounded transport timeout and the edit's ID.
    pub fn deliver<M: 'static, R, E>(
        &mut self,
        send: impl FnOnce(&Mutation<K, T>) -> Result<R, E> + Send + 'static,
        reply: impl FnOnce(DeliveryReply<R, E>) -> M + Send + 'static,
    ) -> Cmd<M>
    where
        K: Send + 'static,
        T: Send + 'static,
    {
        match self.prepare_delivery() {
            Some(request) => Cmd::perform(move || {
                let result = send(request.mutation());
                reply(request.finish(result))
            }),
            None => Cmd::none(),
        }
    }

    /// Return the outcome of the current attempt, or `None` for a stale
    /// reply. Failed edits remain at the front. Checkpoint after success.
    pub fn apply_delivery<R, E>(&mut self, reply: DeliveryReply<R, E>) -> Option<Result<R, E>> {
        if !self.queue().owns(&reply.ticket) {
            return None;
        }
        if reply.result.is_ok() {
            self.state.update(|q| q.acknowledge(&reply.ticket));
            self.removed();
        } else {
            self.state.update(|q| q.retry(&reply.ticket));
        }
        Some(reply.result)
    }

    /// Release an attempt after transport interruption. This does not stop
    /// a remote operation. Its reply, if received, will be ignored.
    pub fn cancel_delivery(&mut self) -> bool {
        if !self.queue().in_flight() {
            return false;
        }
        self.state.update(|q| q.active = None);
        true
    }

    /// Remove the first idle edit after manual conflict resolution. Save
    /// the decision before quitting. A running attempt must finish first.
    pub fn discard(&mut self) -> Option<Mutation<K, T>> {
        if self.queue().in_flight() || self.queue().is_empty() {
            return None;
        }
        let removed = self.state.update(Outbox::discard)?;
        self.removed();
        Some(removed)
    }

    fn removed(&mut self) {
        self.confirmed = self.confirmed.saturating_sub(1);
        self.writing = self.writing.saturating_sub(1);
    }
}
