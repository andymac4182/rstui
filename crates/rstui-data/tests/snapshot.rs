//! Scope, elapsed time, live-work precedence and document round trips.
use rstui_data::{
    CachePolicy, CacheSnapshot, CacheTime, DataError, Document, Fetch, Hydration, JsonFile,
    QueryGraph, ResourceCache, json,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant, SystemTime};

// No Clone bound. Do not accidentally duplicate the payload to persist it.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Value(String);
type Cache = ResourceCache<u32, Value, &'static str>;

fn value(s: &str) -> Value {
    Value(s.into())
}
fn at(t: Instant, n: u64) -> CacheTime {
    CacheTime {
        instant: t + Duration::from_secs(n),
        wall: SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + n),
    }
}
fn policy(n: usize) -> CachePolicy {
    CachePolicy {
        capacity: n,
        fresh_for: Duration::from_secs(10),
        retain_for: Duration::from_secs(90),
    }
}
const TTL: Duration = Duration::from_secs(60);

#[test]
fn no_optimistic_private_or_unconfirmed_values() {
    let t = Instant::now();
    let mut old = Cache::new(policy(10));
    old.insert(1, value("saved"), t).unwrap();
    let _save = old.optimistic(1, value("draft"), at(t, 1).instant).unwrap();
    old.insert(2, value("private"), t).unwrap();
    let _new = old.optimistic(3, value("unsaved"), t).unwrap();
    old.insert(4, value("last good"), t).unwrap();
    let failed = old.request(4, t, Fetch::Refresh).unwrap().unwrap();
    assert!(old.apply(failed.finish(Err("service failure")), t));
    old.insert(5, value("invalid"), t).unwrap();
    old.invalidate(&5);
    let _pending = old.request(6, t, Fetch::Refresh).unwrap().unwrap();
    let bytes = json::to_string(&old.dehydrate("work", at(t, 2), |k, _| *k != 2)).unwrap();
    for secret in ["private", "service failure", "draft", "unsaved"] {
        assert!(!bytes.contains(secret));
    }
    assert_eq!(old.read(&1, t).value, Some(&value("draft")));
    let entries: CacheSnapshot<u32, Value> = json::from_str(&bytes).unwrap();
    assert_eq!(entries.len(), 3);
    let mut cache = Cache::new(policy(10));
    assert_eq!(
        cache.hydrate(entries, "work", at(t, 8), TTL),
        Hydration::Restored(3)
    );
    let now = at(t, 8).instant;
    let first = cache.info(&1, now).unwrap();
    assert_eq!(first.resource.value, Some(&value("saved")));
    assert_eq!(first.age, Some(Duration::from_secs(8)));
    assert!(!first.resource.stale);
    assert!(!first.resource.pending);
    assert!(
        cache
            .request(1, at(t, 9).instant, Fetch::IfStale)
            .unwrap()
            .is_none()
    );
    assert!(
        cache
            .request(1, at(t, 10).instant, Fetch::IfStale)
            .unwrap()
            .is_some()
    );
    for k in [4, 5] {
        let r = cache.read(&k, now);
        assert!(r.value.is_some() && r.stale && r.error.is_none() && !r.pending);
    }
}

#[test]
fn respect_scope_clock_age_and_current_ttl() {
    let t = Instant::now();
    let mut old = Cache::new(policy(2));
    old.insert(1, value("one"), t).unwrap();
    old.insert(2, value("two"), at(t, 10).instant).unwrap();
    let bytes = json::to_vec(&old.dehydrate("work:v2", at(t, 10), |_, _| true)).unwrap();
    let snap = || json::from_slice(&bytes).unwrap();
    let mut cache = Cache::new(CachePolicy {
        fresh_for: Duration::from_secs(30),
        ..policy(2)
    });
    for (key, time, expected) in [
        ("other", 11, Hydration::WrongScope),
        ("work:v2", 9, Hydration::ClockReversed),
        ("work:v2", 70, Hydration::Expired),
    ] {
        assert_eq!(cache.hydrate(snap(), key, at(t, time), TTL), expected);
        assert!(cache.is_empty());
    }
    assert_eq!(
        cache.hydrate(snap(), "work:v2", at(t, 11), TTL),
        Hydration::Restored(2)
    );
    assert!(cache.read(&1, at(t, 11).instant).stale); // Already stale on the exporting machine.
    assert!(!cache.read(&2, at(t, 11).instant).stale);
    let mut short = Cache::new(CachePolicy {
        fresh_for: Duration::ZERO,
        ..policy(2)
    });
    assert_eq!(
        short.hydrate(snap(), "work:v2", at(t, 11), TTL),
        Hydration::Restored(2)
    );
    assert!(short.read(&2, at(t, 11).instant).stale);
}

#[test]
fn restore_recent_first_without_replacing_pending_or_live_keys() {
    let t = Instant::now();
    let mut old = Cache::new(policy(6));
    for k in 1..=5 {
        old.insert(k, value("saved"), at(t, k.into()).instant)
            .unwrap();
    }
    old.touch(&2, at(t, 6).instant);
    let bytes = json::to_vec(&old.dehydrate("x", at(t, 7), |_, _| true)).unwrap();
    let snap = || json::from_slice(&bytes).unwrap();
    let mut cache = Cache::new(policy(3));
    let now = at(t, 10);
    cache.insert(5, value("live"), now.instant).unwrap();
    let request = cache
        .request(4, now.instant, Fetch::Refresh)
        .unwrap()
        .unwrap();
    assert_eq!(cache.hydrate(snap(), "x", now, TTL), Hydration::Restored(1));
    assert_eq!(cache.read(&5, now.instant).value, Some(&value("live")));
    assert_eq!(
        cache.info(&2, now.instant).unwrap().idle,
        Duration::from_secs(4)
    );
    assert!(cache.read(&4, now.instant).loading());
    assert!(cache.apply(request.finish(Ok(value("latest"))), now.instant));
    assert_eq!(cache.hydrate(snap(), "x", now, TTL), Hydration::Restored(0));
    let mut small = Cache::new(CachePolicy {
        retain_for: Duration::from_secs(5),
        ..policy(8)
    });
    assert_eq!(small.hydrate(snap(), "x", now, TTL), Hydration::Restored(1));
    assert_eq!(small.prune(at(t, 11).instant), 1);
}

#[test]
fn graph_loads_only_known_inputs_and_revalidates_in_order() {
    let t = Instant::now();
    let mut old = Cache::new(policy(3));
    for k in 0..3 {
        old.insert(k, value("cached"), t).unwrap();
    }
    let bytes = json::to_vec(&old.dehydrate("both", at(t, 0), |_, _| true)).unwrap();
    let mut graph = QueryGraph::<u32, Value, ()>::new(policy(2), [1, 2], [(1, 2)]).unwrap();
    assert_eq!(
        graph.hydrate(json::from_slice(&bytes).unwrap(), "both", at(t, 1), TTL),
        Hydration::Restored(2)
    );
    let now = at(t, 1).instant;
    assert!(graph.cache().info(&0, now).is_none());
    graph.watch(&[2], now).unwrap();
    let first = graph.request(now).unwrap();
    assert_eq!(*first.key(), 1);
    assert!(graph.request(now).is_none());
    assert_eq!(graph.cache().read(&2, now).value, Some(&value("cached")));
    assert!(graph.apply(first.finish(Ok(value("ready"))), now));
    assert_eq!(*graph.request(now).unwrap().key(), 2);
}

fn files(doc: &Document) {
    let t = Instant::now();
    let mut old = Cache::new(policy(1));
    old.insert(1, value("data"), t).unwrap();
    let (missing, revision) = doc.load::<CacheSnapshot<u32, Value>>().unwrap();
    assert!(missing.is_none());
    let borrowed = old.dehydrate("x", at(t, 0), |_, _| true);
    let next = revision.save(&borrowed).unwrap();
    for bytes in [b"".as_slice(), b"{", b"[]{}", b"false,true", b"[\xff]"] {
        assert!(next.save_json(bytes).is_err());
    }
    let encoded = json::to_vec(&old.dehydrate("x", at(t, 2), |_, _| true)).unwrap();
    next.save_json(&encoded).unwrap();
    assert!(matches!(next.save_json(b"{}"), Err(DataError::Conflict)));
    let (loaded, _) = doc.load::<CacheSnapshot<u32, Value>>().unwrap();
    let mut cache = Cache::new(policy(1));
    assert_eq!(
        cache.hydrate(loaded.unwrap(), "x", at(t, 3), TTL),
        Hydration::Restored(1)
    );
    assert_eq!(cache.read(&1, t).value, Some(&value("data")));
}
#[test]
fn bytes_and_borrowed_queries_in_files() {
    let dir = tempfile::tempdir().unwrap();
    files(&Document::json(JsonFile::new(
        dir.path().join("items.json"),
        1,
    )));
}
#[cfg(feature = "sqlite")]
#[test]
fn bytes_and_borrowed_queries_in_sqlite() {
    let dir = tempfile::tempdir().unwrap();
    files(&Document::sqlite(dir.path().join("items.db"), "view", "queries", 1).unwrap());
}

#[test]
fn borrowed_pairs_match_owned_snapshot_and_restore_stale() {
    let mut old = ResourceCache::<u64, String>::new(CachePolicy::default());
    let t = Instant::now();
    for i in 1..=10 {
        old.insert(i, i.to_string(), t).unwrap();
    }
    let _pending = old.optimistic(2, "draft".to_owned(), t).unwrap();
    let expected = json::to_vec(&old.snapshot()).unwrap();
    assert_eq!(
        json::to_vec(&old.snapshot_ref(|_, _| true)).unwrap(),
        expected
    );
    let bytes = json::to_vec(&old.snapshot_ref(|k, v| *k % 2 == 0 && v != "10")).unwrap();
    let mut cache = ResourceCache::<u64, String>::new(CachePolicy::default());
    let values = json::from_slice::<Vec<(u64, String)>>(&bytes).unwrap();
    assert_eq!(cache.restore(values, t), 4);
    assert_eq!(cache.read(&2, t).value.map(String::as_str), Some("2"));
    assert!(cache.read(&2, t).stale);
}

#[test]
fn very_old_and_duplicate_rows_do_not_displace_live_data() {
    let mut source = Cache::new(policy(4));
    let t = Instant::now();
    source.insert(1, value("older"), t).unwrap();
    let mut tree = json::to_value(source.dehydrate("a", at(t, 2), |_, _| true)).unwrap();
    tree["rows"] = json::json!([
        [1, "one", null, 0],
        [1, "two", 0, 0],
        [2, "future", u64::MAX, u64::MAX],
        [3, "three", u64::MAX, 0]
    ]);
    let restored = json::from_value(tree).unwrap();
    let mut cache = Cache::new(policy(4));
    assert_eq!(
        cache.hydrate(restored, "a", at(t, 2), TTL),
        Hydration::Restored(2)
    );
    assert_eq!(cache.read(&1, t).value, Some(&value("one")));
    assert!(cache.read(&3, at(t, 2).instant).stale);
    assert!(cache.read(&2, t).value.is_none());
}

#[test]
fn fresh_clock_origins_preserve_elapsed_time_recency_and_pruning() {
    let start = Instant::now();
    let mut source = Cache::new(policy(3));
    source.insert(7, value("old"), start).unwrap();
    source
        .insert(9, value("new"), at(start, 2).instant)
        .unwrap();
    let first = json::to_vec(&source.dehydrate("app", at(start, 3), |_, _| true)).unwrap();
    // Only the wall clock is shared across launches.
    let launched = |seconds| CacheTime {
        instant: start,
        wall: at(start, seconds).wall,
    };
    let mut next = Cache::new(policy(3));
    let mut snapshot: CacheSnapshot<u32, Value> = json::from_slice(&first).unwrap();
    snapshot.retain(|_, v| !v.0.is_empty());
    assert_eq!(
        next.hydrate(snapshot, "app", launched(4), TTL),
        Hydration::Restored(2)
    );
    next.touch(&7, at(start, 1).instant);
    let exported = CacheTime {
        instant: at(start, 2).instant,
        wall: at(start, 6).wall,
    };
    let second = json::to_vec(&next.dehydrate("app", exported, |_, _| true)).unwrap();
    let mut cache = Cache::new(policy(2));
    let now = launched(8);
    assert_eq!(
        cache.hydrate(json::from_slice(&second).unwrap(), "app", now, TTL),
        Hydration::Restored(2)
    );
    let older = cache.info(&7, start).unwrap();
    assert_eq!(older.age, Some(Duration::from_secs(8)));
    assert_eq!(older.idle, Duration::from_secs(3));
    assert_eq!(cache.info(&9, start).unwrap().idle, Duration::from_secs(6));
    assert!(!older.resource.stale);
    assert!(cache.read(&7, at(start, 2).instant).stale);
    cache
        .insert(8, value("local"), at(start, 3).instant)
        .unwrap();
    assert!(cache.read(&9, at(start, 3).instant).value.is_none());
    assert!(cache.read(&7, at(start, 3).instant).value.is_some());
    assert_eq!(cache.prune(at(start, 87).instant), 1);
    assert_eq!(cache.prune(at(start, 93).instant), 1);
}

#[test]
fn filtering_restored_values_happens_before_capacity_selection() {
    let start = Instant::now();
    let mut first = Cache::new(policy(2));
    first.insert(7, value("safe"), start).unwrap();
    first
        .insert(9, value("gone"), at(start, 2).instant)
        .unwrap();
    let data = json::to_vec(&first.dehydrate("app", at(start, 4), |_, _| true)).unwrap();
    let mut snapshot: CacheSnapshot<u32, Value> = json::from_slice(&data).unwrap();
    snapshot.retain(|_, v| v.0 == "safe");
    assert_eq!(snapshot.len(), 1);
    let mut next = Cache::new(policy(1));
    assert_eq!(
        next.hydrate(snapshot, "app", at(start, 5), TTL),
        Hydration::Restored(1)
    );
    assert_eq!(
        next.read(&7, at(start, 5).instant).value,
        Some(&value("safe"))
    );
}
