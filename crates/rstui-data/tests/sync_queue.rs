//! Simulate the dispatcher without serving traffic or sleeping.
use rstui_data::{
    CheckpointFailure, DataError, DeliveryRequest, Document, JsonFile, Retry, SyncFailure,
    SyncOutcome, SyncQueue, SyncReply, SyncWork,
};
use std::time::{Duration, Instant};

type Queue = SyncQueue<u32, u32, &'static str>;
fn open(doc: &Document) -> Queue {
    Queue::load(
        doc,
        8,
        Retry {
            retries: 2,
            initial: Duration::from_secs(1),
            max: Duration::from_secs(4),
        },
    )
    .unwrap()
}

fn checkpoint(q: &mut Queue, now: Instant) {
    let Some(SyncWork::Save(save)) = q.poll(now) else {
        panic!("expected local checkpoint")
    };
    assert!(q.poll(now).is_none());
    assert!(!q.can_close());
    assert_eq!(
        q.apply::<()>(SyncReply::Saved(save.write()), now).unwrap(),
        SyncOutcome::Saved
    );
}

fn next(q: &mut Queue, now: Instant) -> DeliveryRequest<u32, u32> {
    let Some(SyncWork::Deliver(job)) = q.poll(now) else {
        panic!("expected delivery")
    };
    assert!(q.poll(now).is_none());
    assert!(!q.can_close());
    job
}

fn fail(q: &mut Queue, now: Instant, error: SyncFailure<&'static str>) {
    let job = next(q, now);
    let reply = job.finish(Err::<(), _>(error));
    assert_eq!(
        q.apply(SyncReply::Delivered(reply), now).unwrap(),
        SyncOutcome::Failed
    );
    assert_eq!(q.failure(), Some(&error));
}

#[test]
fn saves_offline_then_replays_and_checks_stale_completions() {
    let dir = tempfile::tempdir().unwrap();
    let doc = Document::json(JsonFile::new(dir.path().join("offline.json"), 1));
    let now = Instant::now();
    let mut q = open(&doc);
    q.set_online(false);
    q.enqueue(5, 40).unwrap();
    assert!(!q.can_close());
    checkpoint(&mut q, now);
    assert!(q.can_close());
    assert!(q.poll(now).is_none());
    let mut q = open(&doc);
    let old = next(&mut q, now);
    assert!(q.cancel_delivery());
    let job = next(&mut q, now);
    assert_eq!(job.mutation().id, 5);
    q.enqueue(6, 41).unwrap();
    assert_eq!(
        q.apply(SyncReply::Delivered(old.finish(Ok(1))), now)
            .unwrap(),
        SyncOutcome::Obsolete
    );
    assert_eq!(
        q.apply(SyncReply::Delivered(job.finish(Ok(2))), now)
            .unwrap(),
        SyncOutcome::Accepted(2)
    );
    checkpoint(&mut q, now);
    let restarted = open(&doc);
    assert_eq!(restarted.queue().len(), 1);
    assert_eq!(restarted.queue().pending().next().unwrap().id, 6);
}

#[test]
fn backoff_stops_and_manual_retry_cannot_discard_a_different_operation() {
    let dir = tempfile::tempdir().unwrap();
    let doc = Document::json(JsonFile::new(dir.path().join("retry.json"), 1));
    let mut now = Instant::now();
    let mut q = open(&doc);
    q.enqueue(5, 40).unwrap();
    q.enqueue(6, 41).unwrap();
    checkpoint(&mut q, now);
    for delay in [1, 2] {
        fail(&mut q, now, SyncFailure::Transient("timeout"));
        let due = now + Duration::from_secs(delay);
        assert_eq!(q.deadline(), Some(due));
        checkpoint(&mut q, now);
        assert!(q.poll(due - Duration::from_millis(1)).is_none());
        q.set_online(false);
        assert_eq!(q.deadline(), None);
        assert!(q.poll(due).is_none());
        q.set_online(true);
        let permit = q.request_discard().unwrap();
        assert_eq!(q.deadline(), None);
        assert!(q.poll(due).is_none());
        assert!(q.cancel_discard(permit));
        now = due;
    }
    fail(&mut q, now, SyncFailure::Transient("timeout"));
    assert!(q.deadline().is_none());
    checkpoint(&mut q, now);
    assert!(q.poll(now + Duration::from_secs(500)).is_none());
    let stale = q.request_discard().unwrap();
    assert!(q.retry());
    fail(&mut q, now, SyncFailure::Conflict("version mismatch"));
    assert!(q.deadline().is_none());
    let current = q.request_discard().unwrap();
    assert!(!q.cancel_discard(stale));
    assert!(q.confirm_discard(stale).is_none());
    assert_eq!(q.confirm_discard(current).unwrap().id, 5);
    assert!(q.confirm_discard(current).is_none());
    checkpoint(&mut q, now);
    fail(&mut q, now, SyncFailure::Rejected("access"));
    assert!(q.deadline().is_none());
    assert!(q.confirm_discard(current).is_none());
    checkpoint(&mut q, now);
    assert_eq!(open(&doc).queue().pending().next().unwrap().id, 6);
}

#[test]
fn writer_conflict_must_be_resolved_before_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let doc = Document::json(JsonFile::new(dir.path().join("same.json"), 1));
    let now = Instant::now();
    let mut a = open(&doc);
    let mut b = open(&doc);
    a.enqueue(1, 10).unwrap();
    b.enqueue(2, 20).unwrap();
    checkpoint(&mut a, now);
    let Some(SyncWork::Save(write)) = b.poll(now) else {
        panic!()
    };
    assert!(matches!(
        b.apply::<()>(SyncReply::Saved(write.write()), now),
        Err(DataError::Conflict)
    ));
    assert_eq!(b.checkpoint_failure(), Some(CheckpointFailure::Reload));
    assert!(!b.retry());
    assert!(!b.can_close());
    assert!(b.poll(now).is_none());
    assert_eq!(b.queue().pending().next().unwrap().id, 2);
    assert_eq!(open(&doc).queue().pending().next().unwrap().id, 1);
}

#[test]
fn failed_local_write_pauses_the_queue_and_allows_retry() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("offline");
    let file = parent.join("pending.json");
    let doc = Document::json(JsonFile::new(&file, 1));
    let mut q = open(&doc);
    let now = Instant::now();
    q.enqueue(1, 10).unwrap();
    // Prevent directory creation without racing the expected target stamp.
    std::fs::write(&parent, b"temporary obstruction").unwrap();
    let Some(SyncWork::Save(write)) = q.poll(now) else {
        panic!()
    };
    assert!(matches!(
        q.apply::<()>(SyncReply::Saved(write.write()), now),
        Err(DataError::Io(_))
    ));
    assert_eq!(q.checkpoint_failure(), Some(CheckpointFailure::Retry));
    assert!(q.poll(now).is_none());
    std::fs::rename(&parent, dir.path().join("moved")).unwrap();
    assert!(q.retry());
    checkpoint(&mut q, now);
    assert!(q.can_close());
}

#[test]
fn confirming_while_a_save_is_in_progress_checkpoints_the_discard_before_more_work() {
    let dir = tempfile::tempdir().unwrap();
    let doc = Document::json(JsonFile::new(dir.path().join("queue.json"), 1));
    check_discard_during_save(&doc);
    #[cfg(feature = "sqlite")]
    check_discard_during_save(
        &Document::sqlite(dir.path().join("queue.db"), "test", "pending", 1).unwrap(),
    );
}

fn check_discard_during_save(doc: &Document) {
    let now = Instant::now();
    let mut q = open(doc);
    q.enqueue(1, 10).unwrap();
    q.enqueue(2, 20).unwrap();
    checkpoint(&mut q, now);
    fail(&mut q, now, SyncFailure::Conflict("conflict"));
    let permit = q.request_discard().unwrap();
    let Some(SyncWork::Save(save)) = q.poll(now) else {
        panic!("save attempt count")
    };
    assert_eq!(q.confirm_discard(permit).unwrap().id, 1);
    assert_eq!(
        q.apply::<()>(SyncReply::Saved(save.write()), now).unwrap(),
        SyncOutcome::Saved
    );
    assert!(!q.can_close());
    checkpoint(&mut q, now);
    assert_eq!(open(doc).queue().pending().next().unwrap().id, 2);
    assert_eq!(next(&mut q, now).mutation().id, 2);
}
