//! Graph scheduling, stale data, cancellation and dependency isolation.

use rstui_data::{CachePolicy, QueryGraph, QueryGraphError, QueryStep::*};
use std::time::{Duration, Instant};

type Graph = QueryGraph<u32, u32, &'static str>;
fn diamond() -> Graph {
    Graph::new(
        CachePolicy::default(),
        [0, 1, 2, 3, 4, 5],
        [(0, 1), (0, 2), (0, 1), (1, 3), (2, 3), (3, 4)],
    )
    .unwrap()
}
fn finish(g: &mut Graph, now: Instant, key: u32) {
    let request = g.request(now).unwrap();
    assert_eq!(*request.key(), key);
    assert!(g.apply(request.finish(Ok(key)), now));
}
#[test]
fn diamond_releases_both_siblings_then_waits_for_out_of_order_replies() {
    let mut g = diamond();
    let t = Instant::now();
    g.watch(&[3, 4, 4], t).unwrap();
    assert_eq!(g.inspect().filter(|(_, watched, _)| *watched).count(), 2);
    assert_eq!(g.inputs(&3).copied().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(g.step(&4), Some(Waiting));
    assert_eq!(g.step(&5), Some(Idle));
    finish(&mut g, t, 0);
    let a = g.request(t).unwrap();
    let b = g.request(t).unwrap();
    assert_eq!((*a.key(), *b.key()), (1, 2));
    assert_eq!(g.in_flight(), 2);
    assert!(g.request(t).is_none());
    assert!(g.apply(b.finish(Ok(2)), t));
    assert!(g.request(t).is_none());
    assert!(g.apply(a.finish(Ok(1)), t));
    finish(&mut g, t, 3);
    finish(&mut g, t, 4);
    assert_eq!(g.step(&4), Some(Ready));
    assert_eq!(g.in_flight(), 0);
    g.revalidate(t);
    assert!(g.request(t).is_none());
    // Invalidate the visible and hidden branches, without reloading siblings.
    g.watch(&[3], t).unwrap();
    g.invalidate(&1, t);
    assert!(g.cache().read(&4, t).stale);
    assert_eq!(g.cache().read(&4, t).value, Some(&4));
    assert!(!g.cache().read(&2, t).stale);
    finish(&mut g, t, 1);
    finish(&mut g, t, 3);
    assert!(g.request(t).is_none());
    g.watch(&[4], t).unwrap();
    finish(&mut g, t, 4);
    assert_eq!(g.cache().stats().loads, 8);
}
#[test]
fn reject_impossible_inputs_before_mutation() {
    let t = Instant::now();
    let mut g = diamond();
    g.watch(&[1], t).unwrap();
    assert_eq!(g.watch(&[99], t), Err(QueryGraphError::Unknown));
    assert_eq!(g.insert(1, 42, t), Err(QueryGraphError::Inputs));
    assert!(!g.invalidate(&99, t));
    assert!(g.inputs(&99).next().is_none());
    assert_eq!(g.step(&0), Some(Queued));
    let policy = CachePolicy {
        capacity: 1,
        ..CachePolicy::default()
    };
    assert_eq!(
        Graph::new(policy, [1, 1], []).unwrap_err(),
        QueryGraphError::Duplicate
    );
    assert_eq!(
        Graph::new(policy, [1, 2], []).unwrap_err(),
        QueryGraphError::Capacity
    );
    assert_eq!(
        Graph::new(policy, [1], [(2, 1)]).unwrap_err(),
        QueryGraphError::Unknown
    );
    assert_eq!(
        Graph::new(CachePolicy::default(), [1, 2, 3], [(1, 2), (2, 3), (3, 1)]).unwrap_err(),
        QueryGraphError::Cycle
    );
}
#[test]
fn cancelling_one_target_preserves_shared_work_and_accounts_for_old_requests() {
    let t = Instant::now();
    let mut g = diamond();
    g.set_limit(1);
    g.watch(&[4], t).unwrap();
    let parent = g.request(t).unwrap();
    g.watch(&[2, 1], t).unwrap();
    assert!(!parent.cancellation().cancelled());
    assert!(g.apply(parent.finish(Ok(0)), t));
    let cancelled = g.request(t).unwrap();
    assert_eq!(*cancelled.key(), 1);
    g.watch(&[2], t).unwrap();
    assert!(cancelled.cancellation().cancelled());
    assert!(g.request(t).is_none());
    assert!(!g.apply(cancelled.finish(Ok(99)), t));
    assert_eq!(g.cache().read(&1, t).value, None);
    finish(&mut g, t, 2);
    g.watch(&[], t).unwrap();
    assert!(
        g.inspect()
            .all(|(_, watched, step)| !watched && step == Idle)
    );
}
#[test]
fn errors_block_descendants_preserve_snapshot_and_retry_only_on_trigger() {
    let t = Instant::now();
    let mut g = diamond();
    assert_eq!(g.restore([(0, 80), (3, 33), (100, 123)], t), 2);
    g.set_online(false, t);
    g.watch(&[3, 5], t).unwrap();
    assert!(g.request(t).is_none());
    g.set_online(true, t);
    let account = g.request(t).unwrap();
    assert!(g.apply(account.finish(Err("timeout")), t));
    assert_eq!(g.step(&0), Some(Failed));
    assert_eq!(g.cache().read(&0, t).value, Some(&80));
    assert_eq!(g.cache().read(&3, t).value, Some(&33));
    assert_eq!(g.step(&3), Some(Waiting));
    finish(&mut g, t, 5);
    g.insert(5, 7, t).unwrap();
    assert!(g.request(t).is_none());
    g.invalidate(&0, t);
    finish(&mut g, t, 0);
    finish(&mut g, t, 1);
    finish(&mut g, t, 2);
    finish(&mut g, t, 3);
    assert!(g.request(t).is_none());
}
#[test]
fn live_parent_change_stops_incompatible_results_and_preserves_other_queued_jobs() {
    let t = Instant::now();
    let mut g = diamond();
    g.watch(&[1, 5], t).unwrap();
    finish(&mut g, t, 0);
    finish(&mut g, t, 5);
    let prior = g.request(t).unwrap();
    g.invalidate(&5, t);
    g.insert(0, 42, t).unwrap();
    assert!(prior.cancellation().cancelled());
    assert!(!g.apply(prior.finish(Ok(100)), t));
    assert_eq!(g.cache().read(&0, t).value, Some(&42));
    assert_eq!(g.step(&5), Some(Queued));
    finish(&mut g, t, 5);
    finish(&mut g, t, 1);
    assert_eq!(g.cache().read(&1, t).value, Some(&1));
}
#[test]
fn zero_ttl_and_deep_chains_complete_in_one_round_without_recursion() {
    const N: u32 = 20_000;
    let t = Instant::now();
    let mut g = Graph::new(
        CachePolicy {
            capacity: N as usize,
            fresh_for: Duration::ZERO,
            ..Default::default()
        },
        0..N,
        (1..N).map(|i| (i - 1, i)),
    )
    .unwrap();
    g.watch(&[N - 1], t).unwrap();
    for i in 0..N {
        finish(&mut g, t, i);
    }
    assert!(g.request(t).is_none());
    g.revalidate(t);
    assert_eq!(g.step(&0), Some(Queued));
    assert_eq!(g.step(&(N - 1)), Some(Waiting));
}

#[test]
fn inspect_a_blocked_graph_without_advancing_or_touching_the_cache() {
    let mut g = diamond();
    let now = Instant::now();
    g.set_limit(1);
    g.watch(&[3], now).unwrap();
    g.set_online(false, now);
    assert!(!g.online());
    assert_eq!(g.limit(), 1);
    assert_eq!(g.inputs(&3).len(), 2);
    assert_eq!(g.inputs(&0).len(), 0);
    assert_eq!(g.inputs(&42).len(), 0);
    assert!(g.request(now).is_none());
    assert_eq!((g.queued(), g.in_flight()), (1, 0));
    g.set_online(true, now);
    finish(&mut g, now, 0);
    assert_eq!(g.queued(), 2);
    let job = g.request(now).unwrap();
    assert_eq!((g.queued(), g.in_flight()), (1, 1));
    let stats = g.cache().stats();
    let later = now + Duration::from_millis(20);
    for item in g.cache().inspect(later) {
        let found = g.cache().info(item.key, later).unwrap();
        assert!(std::ptr::eq(item.key, found.key));
        assert_eq!((item.age, item.idle), (found.age, found.idle));
        assert_eq!(item.resource.pending, found.resource.pending);
    }
    assert_eq!(stats, g.cache().stats());
    assert_eq!(
        g.cache().info(&0, later).unwrap().idle,
        Duration::from_millis(20)
    );
    assert!(g.apply(job.finish(Ok(1)), later));
}
