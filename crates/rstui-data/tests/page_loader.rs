//! Cursor lifetime, cancellation, retry and page ownership.
use rstui_data::{
    CachePolicy, Page, PageChange, PageLoader, PageShift,
    PageTarget::{After, Before, First},
    ResourceCache,
};
use std::time::Instant;

type Window = PageLoader<i32, i32, &'static str>;

fn page(start: i32) -> Page<i32, i32> {
    Page {
        items: vec![start, start + 1],
        previous: Some(start - 2),
        next: Some(start + 2),
    }
}

#[test]
fn independent_edges_deduplicate_and_restore_a_readers_position() {
    let mut pages = Window::new(3.try_into().unwrap());
    assert!(pages.request(After).is_none());
    let job = pages.request(First).unwrap();
    assert_eq!(job.target(), First);
    assert!(job.cursor().is_none());
    assert!(pages.request(First).is_none());
    assert_eq!(pages.apply(job.finish(Ok(page(2)))), PageChange::Reset);
    let older = pages.request(Before).unwrap();
    let newer = pages.request(After).unwrap();
    assert_eq!(older.cursor(), Some(&0));
    assert_eq!(newer.cursor(), Some(&4));
    assert!(pages.request(Before).is_none());
    assert!(pages.request(After).is_none());
    assert!(pages.loading(After) && pages.loading(Before));
    assert_eq!(
        pages.apply(newer.finish(Ok(page(4)))),
        PageChange::Extended(PageShift::default())
    );
    let old_index = 1;
    let old_len = pages.pages().len();
    let PageChange::Extended(shift) = pages.apply(older.finish(Ok(page(0)))) else {
        panic!()
    };
    assert_eq!(shift.restore(old_index, old_len), Some(3));
    assert_eq!(pages.pages().get(3), Some(&3));
    assert_eq!(pages.pages().len(), 6);
    assert_eq!(pages.pages().pages().len(), 3);
}

#[test]
fn reset_cancel_and_eviction_cannot_replace_a_newer_edge() {
    let mut pages = Window::new(1.try_into().unwrap());
    pages.reset(page(2));
    let old = pages.request(Before).unwrap();
    let job = pages.request(After).unwrap();
    let shift = pages.apply(job.finish(Ok(page(4))));
    assert_eq!(
        shift,
        PageChange::Extended(PageShift {
            removed_front: 2,
            ..Default::default()
        })
    );
    assert!(old.cancellation().cancelled());
    let new = pages.request(Before).unwrap();
    assert_eq!(new.cursor(), Some(&2));
    assert_eq!(pages.apply(old.finish(Ok(page(0)))), PageChange::Ignored);
    assert!(pages.loading(Before));
    assert!(pages.cancel(Before));
    assert_eq!(pages.apply(new.finish(Err("late"))), PageChange::Ignored);
    assert!(pages.error(Before).is_none());
    let stale = pages.request(After).unwrap();
    pages.clear();
    assert!(stale.cancellation().cancelled());
    assert_eq!(pages.apply(stale.finish(Ok(page(6)))), PageChange::Ignored);
    assert!(pages.pages().is_empty());
}

#[test]
fn a_reload_keeps_rows_on_error_and_exhausted_cursors_skip_work() {
    let mut pages = Window::new(2.try_into().unwrap());
    pages.reset(page(2));
    let old = pages.request(After).unwrap();
    let fresh = pages.request(First).unwrap();
    assert!(old.cancellation().cancelled());
    assert!(pages.request(Before).is_none());
    assert_eq!(pages.pages().get(0), Some(&2));
    assert_eq!(
        pages.apply(fresh.finish(Err("offline"))),
        PageChange::Failed(First)
    );
    assert_eq!(pages.error(First), Some(&"offline"));
    assert_eq!(pages.pages().get(0), Some(&2));
    let retry = pages.request(First).unwrap();
    assert!(pages.error(First).is_none());
    let end = Page {
        items: vec![0],
        previous: None,
        next: None,
    };
    assert_eq!(pages.apply(retry.finish(Ok(end))), PageChange::Reset);
    assert!(pages.request(After).is_none());
    assert!(pages.load(Before, |_, _| panic!(), |_| ()).is_empty());
    assert_eq!(pages.apply(old.finish(Ok(page(4)))), PageChange::Ignored);
    assert_eq!(pages.pages().len(), 1);
}

#[test]
fn take_moves_values_without_cloning_or_discarding_pending_requests() {
    struct Item(u32);
    let mut cache = ResourceCache::<u32, Item>::new(CachePolicy::default());
    let now = Instant::now();
    cache.insert(42, Item(1), now).unwrap();
    let saving = cache.optimistic(42, Item(2), now).unwrap();
    assert!(cache.take(&42).is_none());
    assert!(cache.apply(saving.finish(Ok(Item(3))), now));
    assert_eq!(cache.take(&42).unwrap().0, 3);
    assert!(cache.is_empty());
}

#[test]
fn empty_continuation_keeps_rows_and_the_opposite_request_even_at_capacity() {
    let mut pages = Window::new(1.try_into().unwrap());
    pages.reset(page(2));
    let newer = pages.request(After).unwrap();
    let earlier = pages.request(Before).unwrap();
    let exhausted = Page {
        items: vec![],
        previous: None,
        next: None,
    };
    assert_eq!(
        pages.apply(earlier.finish(Ok(exhausted))),
        PageChange::Extended(PageShift::default())
    );
    assert_eq!(pages.pages().len(), 2);
    assert!(pages.request(Before).is_none());
    assert!(!newer.cancellation().cancelled());
    assert!(matches!(
        pages.apply(newer.finish(Ok(page(4)))),
        PageChange::Extended(_)
    ));
    assert_eq!(pages.pages().get(0), Some(&4));
}
