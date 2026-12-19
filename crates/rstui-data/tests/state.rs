//! Model changes, pagination, typed navigation, bounded input scheduling.
use rstui_data::{
    Batcher, Change, Collection, Debounce, Location, Page, Pages, RateLimit, RouteStack, Selector,
    Store, collection::Projection, pages::Direction::*,
};
use std::{
    num::NonZeroUsize,
    time::{Duration, Instant},
};

fn cap(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

#[test]
fn projected_order_invalidates_on_moves_and_round_trips_with_ids() {
    let mut rows: Collection<_, _> = (0..10_000).map(|k| (k, k % 5)).collect();
    let mut visible = Projection::default();
    assert!(visible.refresh(&rows, |k, _| k % 2 == 0, |a, b| b.1.cmp(&a.1)));
    assert_eq!(visible.indices(&rows).len(), 5000);
    assert_eq!(visible.get(&rows, 0), Some((&4, &4)));
    assert_eq!(visible.position(&rows, &14), Some(1));
    assert!(!visible.refresh(&rows, |_, _| panic!(), |_, _| panic!()));
    rows.apply([Change::Move(14, 0), Change::Remove(4), Change::Upsert(8, 9)]);
    assert_eq!(visible.get(&rows, 0), None);
    assert_eq!(rows.position(&14), Some(0));
    assert_eq!(rows.get(&8), Some(&9));
    visible.refresh(&rows, |_, _| true, |a, b| b.1.cmp(&a.1));
    assert_eq!(visible.get(&rows, 0), Some((&8, &9)));
    let json = serde_json::to_vec(&rows).unwrap();
    let restored: Collection<i32, i32> = serde_json::from_slice(&json).unwrap();
    assert_eq!(restored.rows(), rows.rows());
    for (i, (k, _)) in restored.rows().iter().enumerate() {
        assert_eq!(restored.position(k), Some(i))
    }
    assert!(serde_json::from_str::<Collection<i32, i32>>("[[1,2],[1,3]]").is_err());
    assert!(!visible.current(&restored));
}

#[test]
fn derived_state_has_identity_and_only_observes_changed_results() {
    let mut store = Store::new((3, 4));
    let mut calls = 0;
    let mut total = Selector::new(|t: &(i32, i32)| {
        calls += 1;
        t.0 + t.1
    });
    let rev = total.select(&store).revision();
    assert!(total.select(&store).is_current(&rev));
    store.update(|pair| {
        pair.0 += 1;
        pair.1 -= 1;
    });
    assert!(total.select(&store).is_current(&rev));
    assert!(!store.set((4, 3)));
    let other = Store::new((5, 3));
    assert_eq!(*total.select(&other).get(), 8);
    assert_eq!(total.cached(), Some(&8));
    assert_eq!(calls, 3);
}

fn page(items: &[u8], previous: u8, next: u8) -> Page<u8, u8> {
    Page {
        items: items.to_vec(),
        previous: Some(previous),
        next: Some(next),
    }
}
#[test]
fn cursors_can_arrive_in_both_orders_with_anchor_preservation() {
    let mut list = Pages::new(cap(3));
    list.reset(page(&[4, 5], 3, 6));
    let earlier = list.request(Before).unwrap();
    let later = list.request(After).unwrap();
    let prepend = list.apply(&earlier, page(&[2, 3], 1, 4)).unwrap();
    assert_eq!(prepend.restore(1, 2), Some(3));
    assert_eq!(list.get(3), Some(&5));
    assert!(list.apply(&earlier, page(&[2, 3], 1, 4)).is_none());
    list.apply(&later, page(&[6, 7], 5, 8)).unwrap();
    assert_eq!(list.len(), 6);
    let oldest = list.request(Before).unwrap();
    let shift = list
        .apply(&list.request(After).unwrap(), page(&[8], 7, 9))
        .unwrap();
    assert_eq!(shift.removed_front, 2);
    assert_eq!(shift.restore(3, 6), Some(1));
    assert_eq!(shift.restore(1, 6), None);
    assert_eq!(list.get(1), Some(&5));
    assert!(list.apply(&oldest, page(&[1], 0, 2)).is_none());
    let old = list.request(Before).unwrap();
    list.reset(page(&[4, 5], 3, 6));
    assert!(list.apply(&old, page(&[2, 3], 1, 4)).is_none());
    let empty = list.request(After).unwrap();
    list.apply(&empty, page(&[], 5, 7)).unwrap();
    assert_eq!(list.page_count(), 1);
    assert!(list.apply(&empty, page(&[9], 5, 7)).is_none());
    let new = list.request(After).unwrap();
    assert_eq!(*new.cursor(), 7);
    list.apply(&new, page(&[7], 5, 7)).unwrap();
    assert!(list.request(After).is_none());
    assert_eq!(list.get(2), Some(&7));
    assert_eq!(list.get(3), None);
    let drop_last = list
        .apply(&list.request(Before).unwrap(), page(&[2, 3], 1, 4))
        .unwrap();
    assert_eq!(drop_last.restore(2, 3), Some(4));
    let drop_last = list
        .apply(&list.request(Before).unwrap(), page(&[1], 0, 2))
        .unwrap();
    assert_eq!(drop_last.restore(4, 5), None);
    assert_eq!(list.pages().count(), 3);
}

#[test]
fn rate_debounce_and_batches_have_explicit_deadlines() {
    let t = Instant::now();
    let span = Duration::from_millis(3);
    let mut input = Debounce::new(span);
    input.push("a", t);
    input.push("ab", t + span);
    assert_eq!(input.remaining(t + span), Some(span));
    assert_eq!(input.poll(t + span), None);
    assert_eq!(input.poll(t + span * 2), Some("ab"));
    assert_eq!(input.poll(t + span * 3), None);
    let mut limiter = RateLimit::new(cap(2), span);
    assert!(limiter.acquire(t).is_ok());
    assert!(limiter.acquire(t).is_ok());
    assert_eq!(limiter.acquire(t), Err(span));
    assert!(limiter.acquire(t + span).is_ok());
    let mut queue = Batcher::new(cap(2), span);
    queue.push(1, t).unwrap();
    assert!(!queue.ready(t));
    assert!(queue.ready(t + span));
    queue.push(2, t + span).unwrap();
    assert_eq!(queue.push(3, t + span), Err(3));
    assert!(queue.ready(t));
    assert_eq!(queue.drain().collect::<Vec<_>>(), [1, 2]);
    assert!(queue.is_empty());
    assert!(!queue.ready(t + span * 2));
}

#[test]
fn navigation_can_block_redirect_persist_and_restore() {
    let mut nav = RouteStack::new(Location::new(1, 0), cap(2));
    *nav.state_mut() = 211;
    nav.push(Location::new(2, 0));
    let blocked = nav.try_push(Location::new(3, 1), |_, _| Err("unsaved"));
    assert_eq!(blocked, Err("unsaved"));
    assert!(nav.back());
    assert_eq!(nav.current().state, 211);
    assert!(nav.forward());
    nav.try_push(Location::new(3, 0), |_, _| {
        Ok::<_, ()>(Location::new(4, 11))
    })
    .unwrap();
    let saved = serde_json::to_string(&nav).unwrap();
    let mut restored: RouteStack<i32, i32> = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored, nav);
    assert_eq!(restored.current().route, 4);
    assert!(restored.back());
    assert!(!restored.back());
    restored.push(Location::new(5, 0));
    assert!(!restored.forward());
    assert!(
        serde_json::from_str::<RouteStack<i32, i32>>(
            &saved.replace("\"capacity\":2", "\"capacity\":1")
        )
        .is_err()
    );
}
