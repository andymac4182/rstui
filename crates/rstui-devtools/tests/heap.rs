//! One test per process so another test cannot change the global totals.
use rstui_devtools::alloc::{CountingAllocator, HeapCounters, reallocations, snapshot};
use std::hint::black_box;

#[global_allocator]
static HEAP: CountingAllocator = CountingAllocator::system();

#[test]
fn shrinking_is_visible_even_without_growth_bytes() {
    let mut bytes = Vec::with_capacity(96);
    bytes.extend_from_slice(&[42u8; 17]);
    let first = HeapCounters::read();
    let before = snapshot();
    let calls = reallocations();
    black_box(&mut bytes).shrink_to_fit();
    let shrink = snapshot();
    let resized = HeapCounters::read().delta(&first);
    let shrunk = reallocations();
    black_box(&mut bytes).reserve_exact(47);
    let grow = snapshot();
    let grown = reallocations();
    assert_eq!(
        resized,
        HeapCounters {
            reallocs: 1,
            ..Default::default()
        }
    );
    assert!(!resized.is_zero());
    assert_eq!(shrunk - calls, 1);
    assert_eq!(shrink.delta(&before).bytes, 0);
    assert_eq!(shrink.delta(&before).net_live, -79);
    assert_eq!(grown - shrunk, 1);
    assert_eq!(grow.delta(&shrink).bytes, 47);
    assert_eq!(black_box(&bytes).as_slice(), &[42u8; 17]);
}
