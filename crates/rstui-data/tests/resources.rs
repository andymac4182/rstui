//! Ordering, cancellation and cache lifetimes under a deterministic clock.
use Fetch::{IfStale, Refresh, Replace};
use rstui_data::{Busy, CachePolicy, Fetch, Reply, ResourceCache, Retry};
use rstui_runtime::{App, Cmd, Frame, Harness};
use std::time::{Duration, Instant};

type Cache = ResourceCache<u32, &'static str, &'static str>;
fn cache(capacity: usize) -> Cache {
    Cache::new(CachePolicy {
        capacity,
        fresh_for: Duration::from_secs(5),
        retain_for: Duration::from_secs(12),
    })
}
fn after(t: Instant, secs: u64) -> Instant {
    t + Duration::from_secs(secs)
}

#[test]
fn hits_revalidation_errors_and_old_jobs() {
    let t = Instant::now();
    let mut c = cache(2);
    let job = c.request(1, t, IfStale).unwrap().unwrap();
    assert!(c.read(&1, t).loading());
    assert!(c.request(1, t, Refresh).unwrap().is_none());
    let newer = c.request(1, t, Replace).unwrap().unwrap();
    assert!(job.cancellation().cancelled());
    assert!(!c.apply(job.finish(Ok("late")), t));
    assert!(c.apply(newer.finish(Ok("ok")), t));
    assert!(c.request(1, after(t, 4), IfStale).unwrap().is_none());
    let job = c.request(1, after(t, 5), IfStale).unwrap().unwrap();
    assert!(c.read(&1, after(t, 5)).refreshing());
    assert!(c.apply(job.finish(Err("offline")), after(t, 6)));
    let r = c.read(&1, after(t, 6));
    assert!(r.stale && !r.pending);
    assert_eq!((r.value, r.error), (Some(&"ok"), Some(&"offline")));
    assert_eq!(c.stats().loads, 3);
    assert_eq!(c.stats().hits, 1);
    assert_eq!(c.stats().shared, 1);
    assert_eq!(c.stats().discarded, 1);
}

#[test]
fn invalidation_eviction_and_recreation_discard_stale_completions() {
    let t = Instant::now();
    let mut c = cache(2);
    let job = c.request(1, t, IfStale).unwrap().unwrap();
    c.invalidate_where(|&key| key == 1);
    assert!(job.cancellation().cancelled());
    assert!(!c.apply(job.finish(Ok("old")), t));
    let job = c.request(1, t, Refresh).unwrap().unwrap();
    assert!(c.remove(&1));
    let live = c.request(1, t, Refresh).unwrap().unwrap();
    assert!(!c.apply(job.finish(Ok("late")), t));
    assert!(c.apply(live.finish(Ok("new")), t));
    assert_eq!(c.read(&1, t).value, Some(&"new"));
    let job = c.request(2, t, IfStale).unwrap().unwrap();
    drop(c);
    assert!(job.cancellation().cancelled());
}

#[test]
fn optimistic_writes_commit_or_restore_and_snapshots_exclude_pending() {
    let t = Instant::now();
    let mut c = cache(2);
    c.insert(1, "old", t).unwrap();
    let reading = c.request(1, t, Refresh).unwrap().unwrap();
    let writing = c.optimistic(1, "edit", t).unwrap();
    let creating = c.optimistic(2, "new", t).unwrap();
    assert_eq!(c.committed().collect::<Vec<_>>(), [(&1, &"old")]);
    assert!(reading.cancellation().cancelled());
    assert!(matches!(c.optimistic(1, "edit2", t), Err(Busy)));
    assert!(matches!(c.insert(1, "remote", t), Err(Busy)));
    assert!(c.request(1, t, Replace).unwrap().is_none());
    assert!(c.read(&1, t).saving);
    assert_eq!(c.read(&1, t).value, Some(&"edit"));
    assert!(c.apply(writing.finish(Err("denied")), t));
    assert_eq!(c.read(&1, t).value, Some(&"old"));
    assert!(c.cancel(&2));
    assert!(c.read(&2, t).value.is_none());
    assert!(!c.apply(creating.finish(Ok("late")), t));
    let job = c.optimistic(1, "again", t).unwrap();
    c.invalidate(&1);
    assert!(c.apply(job.finish(Ok("canonical")), t));
    assert_eq!(c.read(&1, t).value, Some(&"canonical"));
    assert!(c.read(&1, t).error.is_none());
}

#[test]
fn capacity_idle_eviction_and_restore_respect_live_data() {
    let t = Instant::now();
    let mut c = cache(2);
    assert!(matches!(cache(0).request(1, t, IfStale), Err(Busy)));
    let a = c.request(1, t, IfStale).unwrap().unwrap();
    let b = c.request(2, t, IfStale).unwrap().unwrap();
    assert!(matches!(c.request(3, t, IfStale), Err(Busy)));
    assert_eq!(c.prune(after(t, 100)), 0);
    c.apply(a.finish(Ok("live")), t);
    c.apply(b.finish(Ok("b")), after(t, 1));
    c.touch(&1, after(t, 2));
    c.insert(3, "hi", after(t, 3)).unwrap();
    assert!(c.read(&2, t).value.is_none());
    assert_eq!(c.stats().evictions, 1);
    c.remove(&3);
    assert_eq!(
        c.restore(
            [(1, "hidden"), (2, "restored"), (3, "ignored")],
            after(t, 4)
        ),
        1
    );
    assert_eq!(c.read(&1, t).value, Some(&"live"));
    assert!(c.read(&2, t).stale);
    assert_eq!(c.prune(after(t, 14)), 1);
    assert_eq!(c.len(), 1);
    assert_eq!(c.prune(after(t, 16)), 1);
    assert!(c.is_empty());
}

#[test]
fn retry_schedule_and_harness_commands() {
    let policy = Retry {
        initial: Duration::from_millis(10),
        max: Duration::from_millis(15),
        retries: 3,
    };
    assert_eq!(policy.delay(0), Some(policy.initial));
    assert_eq!(policy.delay(1), Some(policy.max));
    assert_eq!(policy.delay(2), Some(policy.max));
    assert_eq!(policy.delay(3), None);

    struct Loader(Cache, Instant);
    impl App for Loader {
        type Message = Reply<u32, &'static str, &'static str>;
        fn init(&mut self) -> Cmd<Self::Message> {
            let job = self.0.request(1, self.1, IfStale).unwrap().unwrap();
            let mut calls = 0;
            let retry = job.retrying(
                Retry {
                    retries: 2,
                    ..Default::default()
                },
                |e| *e == "timeout",
                move |_, _| {
                    calls += 1;
                    if calls == 3 {
                        Ok("loaded")
                    } else {
                        Err("timeout")
                    }
                },
                |r| r,
            );
            let cancelled = self
                .0
                .load(
                    2,
                    self.1,
                    Refresh,
                    |_, _| panic!("cancelled before dispatch"),
                    |r| r,
                )
                .unwrap();
            self.0.cancel(&2);
            let third = self
                .0
                .load(
                    3,
                    self.1,
                    IfStale,
                    |k, token| {
                        assert_eq!(*k, 3);
                        assert!(!token.cancelled());
                        Ok("via load")
                    },
                    |r| r,
                )
                .unwrap();
            Cmd::batch([retry, cancelled, third])
        }
        fn update(&mut self, msg: Self::Message) -> Cmd<Self::Message> {
            self.0.apply(msg, self.1);
            Cmd::none()
        }
        fn view(&self, _: &mut Frame<'_>) {}
    }
    let t = Instant::now();
    let h = Harness::new(Loader(cache(3), t), 80, 24);
    assert_eq!(h.app().0.read(&1, t).value, Some(&"loaded"));
    assert_eq!(h.app().0.stats().discarded, 1);
    assert_eq!(h.app().0.read(&3, t).value, Some(&"via load"));
}

#[test]
fn observer_coalesces_focus_ticks_dependencies_and_reconnect() {
    use rstui_data::QueryObserver;
    let mut watch = QueryObserver::new(7).every(Duration::from_secs(15));
    let t = Instant::now();
    let mut c = cache(2);
    watch.set_enabled(false);
    assert_eq!(watch.tick_rate(), None);
    assert!(watch.request(&mut c, t).unwrap().is_none());
    watch.set_enabled(true);
    let first = watch.request(&mut c, t).unwrap().unwrap();
    watch.tick();
    watch.tick();
    assert!(watch.request(&mut c, t).unwrap().is_none());
    assert_eq!(c.stats().shared, 1);
    assert!(c.apply(first.finish(Ok("first")), t));
    watch.set_focused(false);
    watch.tick();
    watch.set_focused(true);
    assert!(watch.request(&mut c, after(t, 2)).unwrap().is_none());
    assert_eq!(c.stats().hits, 1);
    watch.set_online(false);
    watch.set_focused(false);
    watch.refresh();
    watch.set_online(true);
    assert!(watch.request(&mut c, t).unwrap().is_none());
    watch.set_focused(true);
    let update = watch.request(&mut c, after(t, 3)).unwrap().unwrap();
    assert_eq!(c.read(watch.key(), after(t, 3)).value, Some(&"first"));
    assert!(c.apply(update.finish(Ok("updated")), after(t, 3)));
    watch.set_online(false);
    watch.set_online(true);
    assert!(watch.request(&mut c, after(t, 9)).unwrap().is_some());
    assert_eq!(watch.tick_rate(), Some(Duration::from_secs(15)));
    assert_eq!(watch.every(Duration::ZERO).tick_rate(), None);
}

#[test]
fn observer_remembers_work_during_capacity_pressure_or_a_write() {
    use rstui_data::QueryObserver;
    let mut watch = QueryObserver::new(7);
    let t = Instant::now();
    let mut c = cache(1);
    let first = watch.request(&mut c, t).unwrap().unwrap();
    watch.select(8);
    assert!(matches!(watch.request(&mut c, t), Err(Busy)));
    assert!(c.apply(first.finish(Ok("first")), t));
    let second = watch.request(&mut c, t).unwrap().unwrap();
    assert_eq!(second.key(), &8);
    assert!(c.apply(second.finish(Ok("second")), t));
    let saving = c.optimistic(8, "new", t).unwrap();
    watch.refresh();
    assert!(watch.request(&mut c, t).unwrap().is_none());
    assert!(c.apply(saving.finish(Ok("new")), t));
    assert!(watch.request(&mut c, t).unwrap().is_some());
    assert!(watch.request(&mut c, t).unwrap().is_none());
}

#[test]
fn inspector_borrows_cached_values_and_preserves_eviction_order() {
    let now = Instant::now();
    let mut c = cache(2);
    c.insert(1, "first", now).unwrap();
    c.insert(2, "second", after(now, 2)).unwrap();
    let _watch = c.request_ref(&2, after(now, 3), Refresh).unwrap();
    let stats = c.stats();
    let first = c.inspect(after(now, 6)).find(|e| *e.key == 1).unwrap();
    assert_eq!(first.age, Some(Duration::from_secs(6)));
    assert!(first.resource.stale);
    assert_eq!(first.resource.value, Some(&"first"));
    let second = c.inspect(after(now, 6)).find(|e| *e.key == 2).unwrap();
    assert_eq!(second.idle, Duration::from_secs(3));
    assert!(second.resource.refreshing());
    assert_eq!(c.stats(), stats);
    assert!(c.cancel(&2));
    c.insert(3, "third", after(now, 7)).unwrap();
    assert!(c.read(&1, after(now, 7)).value.is_none());
    assert_eq!(c.inspect(now).len(), 2);
}

#[test]
fn prefetch_limits_include_cancelled_jobs_and_unapplied_replies() {
    use rstui_data::PrefetchQueue;
    let mut q = PrefetchQueue::new(3, 2);
    let now = Instant::now();
    let mut c = cache(8);
    for k in 1..=3 {
        assert_eq!(q.enqueue(k), Ok(true));
    }
    assert_eq!(q.enqueue(2), Ok(false));
    assert_eq!(q.enqueue(4), Err(4));
    let a = q.request(&mut c, now).unwrap().unwrap();
    let b = q.request(&mut c, now).unwrap().unwrap();
    assert!(c.cancel(a.key()));
    let held = std::thread::spawn(move || b.finish::<_, &'static str>(Ok("ready")))
        .join()
        .unwrap();
    assert_eq!(q.in_flight(), 2);
    assert!(q.request(&mut c, now).unwrap().is_none());
    assert!(!c.apply(a.finish(Ok("stale")), now));
    assert_eq!(q.in_flight(), 1);
    let third = q.request(&mut c, now).unwrap().unwrap();
    assert_eq!(third.key(), &3);
    q.set_limit(0);
    assert!(c.apply(held, now));
    assert!(c.apply(third.finish(Err("offline")), now));
    assert_eq!(q.in_flight(), 0);
    q.enqueue(2).unwrap();
    q.enqueue(7).unwrap();
    q.enqueue(8).unwrap();
    q.retain(|&k| k != 7);
    assert!(q.request(&mut c, now).unwrap().is_none());
    assert_eq!(q.len(), 2);
    q.set_limit(2);
    let changed = q.request(&mut c, now).unwrap().unwrap();
    assert_eq!(changed.key(), &8);
    assert!(q.is_empty());
    assert!(c.apply(changed.finish(Ok("loaded")), now));
    assert_eq!(q.in_flight(), 0);
}

#[test]
fn prefetch_keeps_the_next_key_when_every_cache_slot_is_busy() {
    let mut c = cache(1);
    let now = Instant::now();
    let mut q = rstui_data::PrefetchQueue::new(1, 2);
    assert_eq!(q.enqueue(8), Ok(true));
    let active = c.request(9, now, Refresh).unwrap().unwrap();
    assert!(matches!(q.request(&mut c, now), Err(Busy)));
    assert_eq!((q.len(), q.in_flight()), (1, 0));
    assert!(c.apply(active.finish(Ok("nine")), now));
    let job = q.request(&mut c, now).unwrap().unwrap();
    assert_eq!(job.key(), &8);
    assert!(c.apply(job.finish(Ok("eight")), now));
}

#[test]
fn retired_cancellation_handles_cannot_be_reactivated_by_refresh_or_rollback() {
    let now = Instant::now();
    let mut c = cache(1);
    let first = c.request(1, now, Refresh).unwrap().unwrap();
    let retained = first.cancellation().clone();
    assert!(c.apply(first.finish(Ok("cached")), now));
    assert!(retained.cancelled());
    let write = c.optimistic(1, "tentative", now).unwrap();
    assert!(retained.cancelled());
    assert!(!write.cancellation().cancelled());
    let old_write = write.cancellation().clone();
    assert!(c.apply(write.finish(Err("rolled back")), now));
    assert_eq!(c.read(&1, now).value, Some(&"cached"));
    let stale = c.request(1, now, Refresh).unwrap().unwrap();
    let fresh = c.request(1, now, Replace).unwrap().unwrap();
    assert!(stale.cancellation().cancelled());
    assert!(!c.apply(stale.finish(Ok("late")), now));
    assert!(!fresh.cancellation().cancelled());
    assert!(retained.cancelled() && old_write.cancelled());
    assert!(c.apply(fresh.finish(Ok("new")), now));
    for _ in 0..1_000 {
        let job = c.request(1, now, Refresh).unwrap().unwrap();
        assert!(!job.cancellation().cancelled());
        assert!(c.apply(job.finish(Ok("new")), now));
    }
    assert!(retained.cancelled() && old_write.cancelled());
}

#[test]
fn pooled_signals_cannot_revive_cancelled_work_across_keys() {
    let now = Instant::now();
    let mut c = cache(4);
    c.reserve_requests(2);
    let mut old = Vec::new();
    for i in 0..32 {
        let key = 1 + i % 4;
        let job = c.request(key, now, Refresh).unwrap().unwrap();
        assert!(!job.cancellation().cancelled());
        old.push(job.cancellation().clone());
        if i % 2 == 0 {
            c.invalidate(&key);
            assert!(!c.apply(job.finish(Ok("late")), now));
        } else {
            assert!(c.apply(job.finish(Ok("current")), now));
        }
        let next = c.request(1 + (key % 4), now, Refresh).unwrap().unwrap();
        assert!(!next.cancellation().cancelled());
        assert!(old.iter().all(|c| c.cancelled()));
        assert!(c.apply(next.finish(Ok("next")), now));
    }
}

#[test]
fn misplaced_reply_cannot_reset_another_caches_signal() {
    let now = Instant::now();
    let mut a = cache(1);
    let mut b = cache(1);
    let job = a.request(1, now, Refresh).unwrap().unwrap();
    assert!(!b.apply(job.finish(Ok("wrong cache")), now));
    let other = b.request(1, now, Refresh).unwrap().unwrap();
    assert!(a.cancel(&1));
    assert!(!other.cancellation().cancelled());
    assert!(b.apply(other.finish(Ok("own value")), now));
    assert_eq!(b.read(&1, now).value, Some(&"own value"));
}
