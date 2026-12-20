//! Live delivery and backpressure with a deterministic terminal.
#![cfg(feature = "async")]

use rstui_core::{Event, Frame, KeyEvent, TestBackend};
use rstui_runtime::{
    App, AsyncEventSource, Cmd, FrameCause, FrameMetrics, FrameObserver, MessageInbox,
    run_async_with_inbox, run_async_with_inbox_and_observer,
};
use std::{
    convert::Infallible,
    future,
    num::NonZeroUsize,
    sync::{
        Arc,
        mpsc::{SendError, TryRecvError, TrySendError},
    },
    time::Duration,
};

#[tokio::test]
async fn a_batch_preserves_ownership_capacity_and_order_across_wraparound() {
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(4).unwrap());
    tx.try_send_batch([]).unwrap();
    assert!(inbox.is_empty());
    tx.try_send_batch(["a", "b", "c"].map(str::to_owned))
        .unwrap();
    assert_eq!(inbox.try_recv().as_deref(), Ok("a"));
    assert_eq!(inbox.try_recv().as_deref(), Ok("b"));
    let words = ["d", "e", "f", "g"].map(str::to_owned);
    let first = words[0].as_ptr();
    let Err(TrySendError::Full(words)) = tx.try_send_batch(words) else {
        panic!("the whole group must fit")
    };
    assert_eq!(words[0].as_ptr(), first);
    assert_eq!(inbox.len(), 1);
    let [d, e, f, g] = words;
    tx.try_send_batch([d, e, f]).unwrap();
    assert_eq!(inbox.len(), 4);
    assert_eq!(tx.try_send(g), Err(TrySendError::Full("g".into())));
    let mut waiting = std::pin::pin!(tx.send("h".to_owned()));
    tokio::select! {
        biased;
        _ = &mut waiting => panic!("still full"),
        () = future::ready(()) => {}
    }
    assert_eq!(inbox.recv().await.as_deref(), Some("c"));
    waiting.await.unwrap();
    inbox.close();
    assert_eq!(tx.try_send_batch([]), Err(TrySendError::Disconnected([])));
    assert_eq!(
        tx.try_send_batch(["i".into()]),
        Err(TrySendError::Disconnected(["i".into()]))
    );
    for expected in ["d", "e", "f", "h"] {
        assert_eq!(inbox.recv().await.as_deref(), Some(expected));
    }
    assert_eq!(inbox.recv().await, None);
}

#[test]
fn an_oversize_group_cannot_consume_a_permit() {
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::MIN);
    assert_eq!(tx.try_send_batch([1, 2]), Err(TrySendError::Full([1, 2])));
    tx.try_send_batch([3]).unwrap();
    assert_eq!(inbox.try_recv(), Ok(3));
    drop(inbox);
    assert_eq!(
        tx.try_send_batch([1, 2]),
        Err(TrySendError::Disconnected([1, 2]))
    );
}

#[test]
fn concurrent_pushes_do_not_interleave_inside_a_group() {
    let (tx, mut inbox) = MessageInbox::channel(NonZeroUsize::new(512).unwrap());
    std::thread::scope(|scope| {
        for producer in 0..2 {
            let sender = tx.clone();
            scope.spawn(move || {
                for seq in 0..64 {
                    sender
                        .try_send_batch([0, 1, 2, 3].map(|n| (producer, seq, n)))
                        .unwrap();
                }
            });
        }
    });
    let mut next = [0; 2];
    while let Ok((id, seq, offset)) = inbox.try_recv() {
        assert_eq!((seq, offset), (next[id], 0));
        for n in 1..4 {
            assert_eq!(inbox.try_recv(), Ok((id, seq, n)));
        }
        next[id] += 1;
    }
    assert_eq!(next, [64, 64]);
}

#[tokio::test]
async fn cancellation_preserves_capacity_and_pending_messages() {
    let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::MIN);
    assert_eq!(rx.capacity(), 1);
    assert!(rx.is_empty());
    tokio::select! {
        biased;
        _ = rx.recv() => panic!("nothing sent"),
        () = future::ready(()) => {}
    }
    tx.try_send(1).unwrap();
    assert_eq!(tx.try_send(2), Err(TrySendError::Full(2)));
    tokio::select! {
        biased;
        _ = tx.send(3) => panic!("no free slots"),
        () = future::ready(()) => {}
    }
    assert_eq!(rx.recv().await, Some(1));
    tx.try_send(4).unwrap();
    assert_eq!(rx.len(), 1);
    assert_eq!(rx.try_recv(), Ok(4));
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
}

#[tokio::test]
async fn closing_wakes_producers_and_keeps_only_accepted_data() {
    let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::MIN);
    tx.send(1).await.unwrap();
    let (a, b, ()) = tokio::join!(biased; tx.send(2),tx.send(3),async{rx.close()});
    assert_eq!(a, Err(SendError(2)));
    assert_eq!(b, Err(SendError(3)));
    assert!(tx.is_closed() && rx.is_closed());
    assert_eq!(tx.try_send(4), Err(TrySendError::Disconnected(4)));
    assert_eq!(rx.recv().await, Some(1));
    assert_eq!(rx.recv().await, None);
    assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
}

#[tokio::test]
async fn receiver_drop_releases_waiters_and_payloads() {
    let (tx, rx) = MessageInbox::channel(NonZeroUsize::MIN);
    let item = Arc::new(42);
    tx.send(Arc::clone(&item)).await.unwrap();
    let (waiting, ()) = tokio::join!(biased; tx.send(Arc::new(6)),async{ drop(rx) });
    assert_eq!(*waiting.unwrap_err().0, 6);
    assert_eq!(Arc::strong_count(&item), 1);
    assert!(tx.is_closed());

    let (tx, mut rx) = MessageInbox::<u32>::channel(NonZeroUsize::MIN);
    let other = tx.clone();
    drop(tx);
    assert!(!rx.is_closed());
    let (received, ()) = tokio::join!(biased; rx.recv(),async{ drop(other) });
    assert_eq!(received, None);
}

#[tokio::test]
async fn several_threads_can_publish_without_losing_order_or_duplicating_values() {
    let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::new(7).unwrap());
    let mut writers = Vec::new();
    for i in 0..4usize {
        let tx = tx.clone();
        let runtime = tokio::runtime::Handle::current();
        writers.push(std::thread::spawn(move || {
            runtime.block_on(async move {
                for seq in 0..4096 {
                    tx.send((i, seq)).await.unwrap();
                }
            })
        }));
    }
    drop(tx);
    let mut expected = [0; 4];
    while let Some((i, seq)) = rx.recv().await {
        assert_eq!(seq, expected[i]);
        expected[i] += 1;
    }
    for t in writers {
        t.join().unwrap();
    }
    assert_eq!(expected, [4096; 4]);
}

struct Idle;
impl AsyncEventSource for Idle {
    type Error = Infallible;
    async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
        future::pending().await
    }
}

#[derive(Default)]
struct Trace(Vec<FrameCause>);

impl FrameObserver for Trace {
    fn on_frame(&mut self, _: &FrameMetrics) {
        panic!("missing cause")
    }
    fn on_batch(&mut self, cause: FrameCause, m: &FrameMetrics) {
        if let FrameCause::Messages(n) = cause {
            assert_eq!(m.events_coalesced, 0);
            assert_eq!(m.input_latency, Duration::ZERO);
            assert!(m.produced && n > 0 && n <= 1024);
        }
        self.0.push(cause);
    }
}

#[derive(Default)]
struct Sequence(u64);

impl App for Sequence {
    type Message = u64;
    fn update(&mut self, value: u64) -> Cmd<u64> {
        if value == 0 {
            return Cmd::quit();
        }
        self.0 += 1;
        assert_eq!(self.0, value);
        Cmd::none()
    }
    fn view(&self, _: &mut Frame<'_>) {}
}

#[tokio::test]
async fn quit_leaves_later_messages_and_frame_counts_match_work() {
    let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::new(5010).unwrap());
    for value in (1..=5000).chain([0, 5001]) {
        tx.try_send(value).unwrap();
    }
    drop(tx);
    let mut trace = Trace::default();
    let done = run_async_with_inbox_and_observer(
        Sequence::default(),
        TestBackend::new(4, 2),
        &mut Idle,
        &mut rx,
        &mut trace,
    )
    .await
    .unwrap();
    assert_eq!(done.0, 5000);
    assert_eq!(rx.recv().await, Some(5001));
    assert_eq!(rx.recv().await, None);
    let count: u32 = trace
        .0
        .iter()
        .map(|cause| match cause {
            FrameCause::Messages(n) => *n,
            _ => panic!("unexpected cause"),
        })
        .sum();
    assert_eq!(count, 5001);
    assert!(trace.0.len() >= 5);
}

#[tokio::test(start_paused = true)]
async fn a_sleeping_app_wakes_without_a_tick_or_keypress() {
    let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::MIN);
    let producer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        for n in [1, 2, 0] {
            tx.send(n).await.unwrap();
        }
    });
    let mut input = Idle;
    let run = run_async_with_inbox(
        Sequence::default(),
        TestBackend::new(2, 1),
        &mut input,
        &mut rx,
    );
    let done = tokio::time::timeout(Duration::from_secs(3), run)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.0, 2);
    producer.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn closing_the_source_does_not_close_the_ui() {
    struct Keys;
    impl AsyncEventSource for Keys {
        type Error = Infallible;
        async fn next_event(&mut self) -> Result<Option<Event>, Infallible> {
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(Some(KeyEvent::char('q').into()))
        }
    }
    struct Screen;
    impl App for Screen {
        type Message = ();
        fn on_event(&self, _: Event) -> Option<()> {
            Some(())
        }
        fn update(&mut self, (): ()) -> Cmd<()> {
            Cmd::quit()
        }
        fn view(&self, _: &mut Frame<'_>) {}
    }
    let (tx, mut rx) = MessageInbox::channel(NonZeroUsize::MIN);
    drop(tx);
    let mut trace = Trace::default();
    run_async_with_inbox_and_observer(
        Screen,
        TestBackend::new(4, 2),
        &mut Keys,
        &mut rx,
        &mut trace,
    )
    .await
    .unwrap();
    assert_eq!(trace.0, [FrameCause::Input(1)]);
}
