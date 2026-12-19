//! Check the eviction index against a full scan, including changing eligibility.
use rstui_data::{CachePolicy, CacheTime, Fetch, Hydration, Request, ResourceCache, json};
use std::time::{Duration, Instant, SystemTime};

fn policy(capacity: usize) -> CachePolicy {
    CachePolicy {
        capacity,
        fresh_for: Duration::from_secs(5),
        retain_for: Duration::from_secs(10),
    }
}

#[test]
fn indexed_replacements_match_a_scan_through_mixed_edits() {
    for capacity in [1, 7, 63, 64, 65, 127, 128, 129, 513] {
        let mut cache = ResourceCache::<usize, usize>::new(policy(capacity));
        let mut jobs = Vec::<Request<usize>>::new();
        let start = Instant::now();
        let also_later = start + Duration::from_secs(2);
        let mut state = 9_u64;
        for i in 0..4_000 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let draw = (state >> 32) as usize;
            let key = draw % (capacity * 2);
            // Unique timestamps, with occasional older timestamps for
            // updates that complete in a different order.
            let now =
                start + Duration::from_micros((16 * i) as u64 + if i % 13 == 0 { 0 } else { 513 });
            match draw % 17 {
                0 | 1 => cache.touch(&key, now),
                2 | 3 => {
                    if let Ok(Some(job)) = cache.request(key, now, Fetch::Replace) {
                        jobs.push(job);
                    }
                }
                4 => {
                    if let Ok(job) = cache.optimistic(key, i, now) {
                        jobs.push(job);
                    }
                }
                5 | 6 if !jobs.is_empty() => {
                    let job = jobs.swap_remove(draw % jobs.len());
                    cache.apply(job.finish(Ok(i)), now);
                }
                7 => {
                    cache.cancel(&key);
                }
                8 => cache.invalidate(&key),
                9 => {
                    cache.remove(&key);
                }
                10 => {
                    cache.take(&key);
                }
                11 if i % 7 == 0 => cache.invalidate_where(|candidate| candidate % 3 == key % 3),
                _ => {}
            }
            while cache.len() < capacity {
                // Replenish holes before comparing an eviction. Use a
                // distinct timestamp for each slot added in this step.
                let missing = (0..2 * capacity)
                    .find(|k| cache.info(k, now).is_none())
                    .unwrap();
                cache
                    .insert(
                        missing,
                        i,
                        now + Duration::from_nanos((cache.len() + 1) as u64),
                    )
                    .unwrap();
            }
            // The probe ID is never present before this insertion.
            let probe = capacity * 2 + i;
            let oldest = cache
                .inspect(also_later)
                .filter(|r| !r.resource.pending)
                .map(|r| r.idle)
                .max();
            let candidates = cache
                .inspect(also_later)
                .filter(|r| !r.resource.pending && Some(r.idle) == oldest)
                .map(|r| *r.key)
                .collect::<Vec<_>>();
            let accepted = cache.insert(probe, i, now).is_ok();
            assert_eq!(accepted, oldest.is_some(), "capacity {capacity}, step {i}");
            assert_eq!(cache.len(), capacity);
            if accepted {
                assert!(
                    candidates.iter().any(|k| cache.info(k, now).is_none()),
                    "capacity {capacity}, step {i}"
                );
            }
        }
    }
}

#[test]
fn all_pending_restore_cancel_prune_and_reuse() {
    const CAP: usize = 113;
    let start = Instant::now();
    let mut cache = ResourceCache::<usize, usize>::new(policy(CAP));
    let mut jobs = (0..CAP)
        .map(|id| cache.request(id, start, Fetch::Refresh).unwrap().unwrap())
        .collect::<Vec<_>>();
    assert!(cache.insert(CAP, CAP, start).is_err());
    let done = jobs.swap_remove(57);
    assert!(cache.apply(done.finish(Ok(1)), start));
    cache.insert(CAP, CAP, start).unwrap();
    assert!(cache.info(&57, start).is_none());
    let now = start + Duration::from_secs(10);
    assert_eq!(cache.prune(now), 1);
    assert_eq!(cache.restore([(57, 2)], now), 1);
    cache.cancel(&3);
    cache.insert(CAP + 1, 1, now).unwrap();
    assert!(cache.info(&3, now).is_none());
    assert!(!cache.apply(jobs.swap_remove(3).finish(Ok(1)), now));
    cache.clear();
    assert!(
        jobs.into_iter()
            .all(|job| !cache.apply(job.finish(Ok(1)), now))
    );
    assert_eq!(cache.restore((0..CAP).map(|i| (i, i)), now), CAP);
    for i in 1..CAP {
        cache.touch(&i, now + Duration::from_secs(1));
    }
    let at = CacheTime {
        instant: now + Duration::from_secs(2),
        wall: SystemTime::now(),
    };
    let bytes = json::to_vec(&cache.dehydrate("rooms", at, |_, _| true)).unwrap();
    cache.clear();
    let restored = json::from_slice(&bytes).unwrap();
    assert_eq!(
        cache.hydrate(restored, "rooms", at, Duration::from_secs(1)),
        Hydration::Restored(CAP)
    );
    cache.insert(CAP, 1, at.instant).unwrap();
    assert!(cache.info(&0, at.instant).is_none());
    assert_eq!(cache.prune(at.instant + Duration::from_secs(9)), CAP - 1);
    assert_eq!(cache.read(&CAP, at.instant).value, Some(&1));
}

#[test]
fn a_sparse_cache_can_refill_after_pruning_without_cloning_keys() {
    #[derive(Debug, Hash, PartialEq, Eq)]
    struct Key(usize);
    impl Clone for Key {
        fn clone(&self) -> Self {
            panic!("replacement must move the key")
        }
    }
    let mut cache = ResourceCache::<Key, usize>::new(policy(1025));
    let start = Instant::now();
    for i in 0..1025 {
        cache.insert(Key(i), i, start).unwrap();
    }
    let now = start + Duration::from_secs(11);
    for i in 0..101 {
        cache.touch(&Key(i), now);
    }
    assert_eq!(cache.prune(now), 924);
    for i in 101..1025 {
        cache
            .insert(Key(i), i, now + Duration::from_micros(i as u64))
            .unwrap();
    }
    for i in 0..101 {
        cache
            .insert(Key(1025 + i), i, now + Duration::from_secs(1))
            .unwrap();
    }
    assert!((0..101).all(|i| cache.info(&Key(i), now).is_none()));
    assert!((101..1126).all(|i| cache.info(&Key(i), now).is_some()));
}

#[test]
fn observers_validate_the_cached_key_after_moving_swapping_and_reusing_slots() {
    use rstui_data::QueryObserver;
    let now = Instant::now();
    let mut cache = ResourceCache::<u64, u64>::new(policy(100));
    let mut observer = QueryObserver::new(99);
    assert!(observer.read(&cache, now).value.is_none());
    for i in 0..99 {
        cache.insert(i, i, now).unwrap();
    }
    let job = observer.request(&mut cache, now).unwrap().unwrap();
    assert!(observer.read(&cache, now).pending);
    cache.apply(job.finish(Ok(123)), now);
    assert_eq!(observer.read(&cache, now).value, Some(&123));
    let mut other = observer.clone();
    assert!(cache.remove(&0)); // last entry now occupies slot zero
    cache.insert(100, 200, now).unwrap();
    assert_eq!(other.read(&cache, now).value, Some(&123));
    let write = cache.optimistic(99, 456, now).unwrap();
    other.refresh();
    assert!(other.request(&mut cache, now).unwrap().is_none());
    assert!(other.read(&cache, now).saving);
    assert!(cache.apply(write.finish(Ok(789)), now));
    let job = other.request(&mut cache, now).unwrap().unwrap();
    cache.remove(&99);
    cache.insert(101, 888, now).unwrap();
    assert!(!cache.apply(job.finish(Ok(102)), now));
    assert!(other.read(&cache, now).value.is_none());
    assert!(observer.read(&cache, now).value.is_none());
    let mut next = ResourceCache::<u64, u64>::new(policy(100));
    next.restore((0..100).rev().map(|i| (i, i + 1000)), now);
    assert_eq!(observer.read(&next, now).value, Some(&1099));
    observer.select(34);
    assert_eq!(observer.read(&next, now).value, Some(&1034));
    assert!(observer.read(&next, now).stale);
    let job = observer.request(&mut next, now).unwrap().unwrap();
    assert!(observer.read(&next, now).pending);
    next.clear();
    next.restore((0..100).map(|i| (i, 3 * i)), now);
    assert!(!next.apply(job.finish(Ok(999)), now));
    assert_eq!(observer.read(&next, now).value, Some(&102));
    next.prune(now + Duration::from_secs(20));
    assert!(observer.read(&next, now).value.is_none());
}

#[test]
fn mounted_observers_do_not_hash_on_draw_or_fresh_focus_hits() {
    use rstui_data::QueryObserver;
    use std::{
        hash::{Hash, Hasher},
        sync::atomic::{AtomicUsize, Ordering},
    };
    static HASHES: AtomicUsize = AtomicUsize::new(0);
    #[derive(Clone, PartialEq, Eq)]
    struct Key(usize);
    impl Hash for Key {
        fn hash<H: Hasher>(&self, state: &mut H) {
            HASHES.fetch_add(1, Ordering::Relaxed);
            self.0.hash(state);
        }
    }
    let now = Instant::now();
    let mut cache = ResourceCache::<Key, usize>::new(policy(100));
    let mut watch = QueryObserver::new(Key(45));
    for i in 0..100 {
        cache.insert(Key(i), i, now).unwrap()
    }
    assert!(watch.request(&mut cache, now).unwrap().is_none());
    HASHES.store(0, Ordering::Relaxed);
    for _ in 0..100 {
        watch.set_focused(false);
        watch.set_focused(true);
        assert!(watch.request(&mut cache, now).unwrap().is_none());
        assert_eq!(watch.read(&cache, now).value, Some(&45));
    }
    assert_eq!(HASHES.load(Ordering::Relaxed), 0);
    assert_eq!(cache.stats().hits, 101);
}
