//! Durable delivery uses the same file and SQLite document semantics.
use rstui_data::{
    DataError, DeliveryReply, Document, DurableOutbox, EnqueueError, JsonFile, SaveReply,
    SaveStatus,
};
use rstui_runtime::{App, Cmd, Frame, Harness};

type Queue = DurableOutbox<u64, String>;

fn for_each_document(test: fn(&Document)) {
    let dir = tempfile::tempdir().unwrap();
    test(&Document::json(JsonFile::new(
        dir.path().join("queue.json"),
        2,
    )));
    #[cfg(feature = "sqlite")]
    test(&Document::sqlite(dir.path().join("queue.db"), "sync", "pending", 2).unwrap());
}

fn save(queue: &mut Queue) {
    let reply = queue.prepare_save().unwrap().write();
    assert_eq!(queue.apply_save(reply).unwrap(), SaveStatus::Clean);
    assert!(!queue.dirty());
}

#[test]
fn never_sends_an_unsaved_tail_or_starves_the_saved_prefix() {
    for_each_document(|doc| {
        let mut q = Queue::load(doc, 5).unwrap();
        assert!(q.prepare_save().is_none());
        q.enqueue(1, "first".into()).unwrap();
        let first = q.prepare_save().unwrap();
        q.enqueue(2, "second".into()).unwrap();
        assert!(q.saving() && q.prepare_save().is_none());
        assert!(q.prepare_delivery().is_none());
        assert_eq!(q.apply_save(first.write()).unwrap(), SaveStatus::Dirty);
        let a = q.prepare_delivery().unwrap();
        assert_eq!(a.mutation().id, 1);
        assert!(q.discard().is_none());
        let second = q.prepare_save().unwrap();
        q.enqueue(3, "third".into()).unwrap();
        assert!(q.prepare_delivery().is_none());
        assert_eq!(q.apply_delivery(a.finish(Ok::<_, ()>(11))), Some(Ok(11)));
        assert!(!q.ready());
        assert_eq!(q.apply_save(second.write()).unwrap(), SaveStatus::Dirty);
        let b = q.prepare_delivery().unwrap();
        assert_eq!(b.mutation().id, 2);
        assert_eq!(q.apply_delivery(b.finish(Ok::<_, ()>(22))), Some(Ok(22)));
        assert!(!q.ready());
        assert!(q.prepare_delivery().is_none());
        save(&mut q);
        assert_eq!(q.discard().unwrap().id, 3);
        save(&mut q);
        assert!(Queue::load(doc, 5).unwrap().queue().is_empty());
    });
}

#[test]
fn interruption_replay_and_late_receipts() {
    for_each_document(|doc| {
        let mut q = Queue::load(doc, 1).unwrap();
        q.enqueue(7, "archive".into()).unwrap();
        save(&mut q);
        assert_eq!(
            q.enqueue(7, "copy".into()),
            Err(EnqueueError::Duplicate(7, "copy".into()))
        );
        assert_eq!(
            q.enqueue(8, "drop".into()),
            Err(EnqueueError::Full(8, "drop".into()))
        );
        assert!(!q.dirty());
        let before_restart = q.prepare_delivery().unwrap();
        save(&mut q);
        drop(q);
        let mut q = Queue::load(doc, 8).unwrap();
        let old = q.prepare_delivery().unwrap();
        assert_eq!(old.mutation().id, before_restart.mutation().id);
        assert_eq!(old.mutation().attempts, 2);
        assert!(q.cancel_delivery());
        assert!(!q.cancel_delivery());
        let job = q.prepare_delivery().unwrap();
        for stale in [before_restart, old] {
            assert_eq!(q.apply_delivery(stale.finish(Ok::<_, ()>(()))), None);
            assert!(q.queue().in_flight());
        }
        assert_eq!(
            q.apply_delivery(job.finish(Err::<(), _>("timeout"))),
            Some(Err("timeout"))
        );
        let retry = q.prepare_delivery().unwrap();
        assert_eq!(retry.mutation().attempts, 4);
        assert_eq!(q.apply_delivery(retry.finish(Ok::<_, ()>(7))), Some(Ok(7)));
        assert!(q.queue().is_empty());
        assert!(q.dirty());
        // A crash here can replay the same key, so the receiver must deduplicate.
        assert_eq!(
            Queue::load(doc, 1)
                .unwrap()
                .queue()
                .pending()
                .next()
                .unwrap()
                .id,
            7
        );
        save(&mut q);
        assert!(Queue::load(doc, 1).unwrap().queue().is_empty());
    });
}

#[test]
fn conflicting_checkpoints_do_not_authorize_delivery() {
    for_each_document(|doc| {
        let mut winner = Queue::load(doc, 2).unwrap();
        let mut other = Queue::load(doc, 2).unwrap();
        winner.enqueue(1, "saved".into()).unwrap();
        other.enqueue(2, "not saved".into()).unwrap();
        let first = winner.prepare_save().unwrap().write();
        let rejected = other.prepare_save().unwrap().write();
        assert_eq!(winner.apply_save(first).unwrap(), SaveStatus::Clean);
        assert!(matches!(
            other.apply_save(rejected),
            Err(DataError::Conflict)
        ));
        assert!(other.dirty() && !other.saving());
        assert!(other.prepare_delivery().is_none());
        let mut restored = Queue::load(doc, 2).unwrap();
        assert_eq!(restored.prepare_delivery().unwrap().mutation().id, 1);
    });
}

struct Sender(Queue, Vec<u64>);
enum Msg {
    Saved(SaveReply),
    Delivered(DeliveryReply<u64, ()>),
}

impl App for Sender {
    type Message = Msg;
    fn init(&mut self) -> Cmd<Msg> {
        self.0.enqueue(7, "archive".into()).unwrap();
        self.0.enqueue(8, "read".into()).unwrap();
        assert!(
            self.0
                .deliver(|_| panic!("sent before save"), Msg::Delivered)
                .is_empty()
        );
        self.0.save(Msg::Saved)
    }

    fn update(&mut self, message: Msg) -> Cmd<Msg> {
        match message {
            Msg::Saved(reply) => {
                self.0.apply_save(reply).unwrap();
                self.0.deliver(|mutation| Ok(mutation.id), Msg::Delivered)
            }
            Msg::Delivered(reply) => {
                self.1.push(self.0.apply_delivery(reply).unwrap().unwrap());
                self.0.save(Msg::Saved)
            }
        }
    }
    fn view(&self, _: &mut Frame<'_>) {}
}

#[test]
fn runtime_delivers_ordered_edits_and_checkpoints_receipts() {
    for_each_document(|doc| {
        let h = Harness::new(Sender(Queue::load(doc, 2).unwrap(), Vec::new()), 80, 24);
        assert_eq!(h.app().1, [7, 8]);
        assert!(!h.app().0.dirty());
        assert!(Queue::load(doc, 2).unwrap().queue().is_empty());
    });
}
