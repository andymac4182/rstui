//! Reducer-clock schedules with replacement, bounded retries and cancellation.
use rstui_data::{Batcher, Pace, Pacer, RateLimit, Retry, RetryState};
use std::{
    num::NonZeroUsize,
    time::{Duration, Instant},
};

fn cap(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}
fn ms(t: u64) -> Duration {
    Duration::from_millis(t)
}

#[test]
fn independent_search_inputs_coalesce_and_cannot_starve() {
    let now = Instant::now();
    let mut pace = Pacer::new(cap(2), Pace::Debounce(ms(50))).max_wait(ms(90));
    assert_eq!(pace.push(1, "a", now), Ok(None));
    pace.push(2, "b", now + ms(10)).unwrap();
    assert_eq!(pace.push(1, "aa", now + ms(30)), Ok(Some("a")));
    assert_eq!(pace.push(3, "full", now + ms(31)), Err((3, "full")));
    assert_eq!(pace.deadline(now + ms(31)), Some(now + ms(60)));
    assert!(pace.poll(now + ms(59)).is_none());
    let b = pace.poll(now + ms(60)).unwrap();
    assert_eq!(b.key(), &2);
    assert_eq!(pace.push(1, "aaa", now + ms(65)), Ok(Some("aa")));
    assert_eq!(pace.deadline(now + ms(65)), Some(now + ms(90)));
    assert!(pace.poll(now + ms(89)).is_none());
    let a = pace.poll(now + ms(90)).unwrap();
    assert_eq!(*a.value(), "aaa");
    assert!(pace.finish(a.ticket()));
    assert!(!pace.finish(a.ticket()));
    assert!(pace.finish(b.ticket()));
    assert!(pace.is_idle());
    assert_eq!(pace.stats().coalesced, 2);
    assert_eq!(pace.stats().rejected, 1);
}

#[test]
fn leading_and_trailing_throttle_survive_completion_and_key_reuse() {
    let now = Instant::now();
    let mut p = Pacer::new(cap(2), Pace::Throttle(ms(100)));
    p.push(1, 11, now).unwrap();
    let a = p.poll(now).unwrap();
    assert!(p.finish(a.ticket()));
    p.push(1, 12, now + ms(1)).unwrap();
    p.push(1, 13, now + ms(2)).unwrap();
    p.push(2, 21, now + ms(2)).unwrap();
    let b = p.poll(now + ms(2)).unwrap();
    assert_eq!(*b.value(), 21);
    assert!(p.finish(b.ticket()));
    assert!(p.flush(&1, now + ms(35)));
    assert!(p.poll(now + ms(99)).is_none());
    assert_eq!(p.deadline(now + ms(99)), Some(now + ms(100)));
    let a = p.poll(now + ms(100)).unwrap();
    assert_eq!(*a.value(), 13);
    assert_eq!(p.stats().throttled, 2);
    assert!(p.finish(a.ticket()));
    assert!(p.push(3, 31, now + ms(101)).is_err());
    assert!(p.push(3, 32, now + ms(102)).is_ok());
    let c = p.poll(now + ms(102)).unwrap();
    assert!(!p.finish(b.ticket()));
    assert!(p.finish(c.ticket()));
    assert_eq!(p.stats().cooling, 2);
    assert!(p.poll(now + ms(202)).is_none());
    assert_eq!(p.stats().cooling, 0);
}

#[test]
fn cancelling_and_replacing_active_workers_preserves_the_limit() {
    let now = Instant::now();
    let mut p = Pacer::new(cap(3), Pace::Immediate).concurrency(cap(1));
    p.push(10, 1, now).unwrap();
    let first = p.poll(now).unwrap();
    p.push(10, 2, now).unwrap();
    assert!(p.cancel(&10));
    assert!(!p.cancel(&10));
    p.push(10, 3, now).unwrap();
    p.push(20, 4, now).unwrap();
    assert_eq!(p.deadline(now), None);
    assert!(p.poll(now).is_none());
    assert!(!p.finish(first.ticket()));
    let second = p.poll(now).unwrap();
    assert_eq!(*second.value(), 3);
    p.push(10, 5, now).unwrap();
    assert!(!p.finish(second.ticket()));
    let third = p.poll(now).unwrap();
    assert_eq!(*third.value(), 4);
    assert!(p.finish(third.ticket()));
    let fourth = p.poll(now).unwrap();
    assert_eq!(*fourth.value(), 5);
    assert!(p.finish(fourth.ticket()));
    assert!(p.is_idle());
    assert_eq!(p.stats().stale, 2);
}

#[test]
fn shared_rate_limit_pause_and_retry_deadlines_interact() {
    let now = Instant::now();
    let mut p = Pacer::new(cap(4), Pace::Immediate)
        .rate_limit(RateLimit::new(cap(2), ms(100)))
        .with_retry(Retry {
            retries: 1,
            initial: ms(30),
            max: ms(30),
        });
    for key in 0..3 {
        p.push(key, key, now).unwrap();
    }
    p.set_paused(true);
    assert!(p.poll(now).is_none());
    assert!(p.deadline(now).is_none());
    p.set_paused(false);
    let a = p.poll(now).unwrap();
    let b = p.poll(now).unwrap();
    assert_eq!(p.retry(a, now), RetryState::Scheduled);
    assert!(p.poll(now).is_none());
    assert_eq!(p.stats().rate_limited, 1);
    assert_eq!(p.deadline(now), Some(now + ms(100)));
    p.push(1, 10, now + ms(20)).unwrap();
    assert_eq!(p.retry(b, now + ms(20)), RetryState::Obsolete);
    let c = p.poll(now + ms(100)).unwrap();
    assert_eq!(c.key(), &2);
    assert!(p.finish(c.ticket()));
    let b = p.poll(now + ms(100)).unwrap();
    assert_eq!(b.value(), &10);
    assert!(p.finish(b.ticket()));
    let a = p.poll(now + ms(200)).unwrap();
    assert_eq!(a.attempt(), 1);
    assert_eq!(p.retry(a, now + ms(200)), RetryState::Exhausted);
    assert!(p.is_idle());
    assert_eq!(p.stats().retries, 1);
}

#[test]
fn the_batch_deadline_preserves_fifo_and_never_hides_rejected_work() {
    let now = Instant::now();
    let mut batch = Batcher::new(cap(3), ms(40));
    assert_eq!(batch.remaining(now), None);
    batch.push(1, now).unwrap();
    batch.push(2, now + ms(1)).unwrap();
    assert_eq!(batch.remaining(now + ms(23)), Some(ms(17)));
    batch.push(3, now + ms(24)).unwrap();
    assert_eq!(batch.remaining(now + ms(24)), Some(Duration::ZERO));
    assert_eq!(batch.push(4, now + ms(25)), Err(4));
    assert!(batch.drain().eq([1, 2, 3]));
    assert!(!batch.ready(now + ms(100)));
}

#[test]
fn generated_updates_match_a_linear_reference_for_each_deadline_and_poll() {
    let origin = Instant::now();
    let mut p = Pacer::new(cap(64), Pace::Debounce(ms(7))).max_wait(ms(20));
    let mut reference = [None::<(Instant, Instant, u32)>; 64];
    let mut seed = 123u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 12
    };
    for seq in 0..50_000 {
        let now = origin + ms((seq / 64) as u64);
        let key = next() as usize % 64;
        match next() % 8 {
            0 => {
                let pending = reference[key].take().is_some();
                assert_eq!(p.cancel(&key), pending);
            }
            1 => {
                assert_eq!(p.flush(&key, now), reference[key].is_some());
                if let Some((_, due, _)) = &mut reference[key] {
                    *due = now;
                }
            }
            2 => {
                let first = reference
                    .iter()
                    .enumerate()
                    .filter_map(|(k, item)| {
                        let (_, due, seq) = (*item)?;
                        Some((due, seq, k))
                    })
                    .min();
                assert_eq!(p.deadline(now), first.map(|(due, _, _)| due.max(now)));
                let expected = first.filter(|(due, _, _)| *due <= now).map(|(_, val, k)| {
                    reference[k] = None;
                    (k, val)
                });
                let actual = p.poll(now).map(|job| {
                    assert!(p.finish(job.ticket()));
                    (*job.key(), *job.value())
                });
                assert_eq!(actual, expected);
            }
            _ => {
                let first = reference[key].map_or(now, |(started, _, _)| started);
                let due = (first + ms(20)).min(now + ms(7));
                assert_eq!(p.push(key, seq, now), Ok(reference[key].map(|(_, _, v)| v)));
                reference[key] = Some((first, due, seq));
            }
        }
        assert_eq!(p.stats().pending, reference.iter().flatten().count());
    }
}

#[test]
fn foreign_tickets_overflow_and_a_reused_key_never_run_early() {
    let now = Instant::now();
    let mut a = Pacer::new(cap(1), Pace::Debounce(Duration::MAX));
    let mut b = Pacer::new(cap(1), Pace::Immediate);
    a.push(9, 0, now).unwrap();
    b.push(9, 0, now).unwrap();
    assert!(a.deadline(now).is_none());
    assert!(a.poll(now).is_none());
    assert!(a.flush(&9, now));
    let aj = a.poll(now).unwrap();
    let bj = b.poll(now).unwrap();
    assert!(!a.finish(bj.ticket()));
    assert!(a.finish(aj.ticket()));
    assert!(b.finish(bj.ticket()));
    a.push(9, 1, now).unwrap();
    assert!(!a.finish(aj.ticket()));
    assert!(a.cancel(&9));
    assert!(a.is_idle());
}
