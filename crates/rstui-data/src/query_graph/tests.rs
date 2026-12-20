use super::*;
use std::time::Duration;

type Graph = QueryGraph<usize, u32, ()>;

fn graph() -> Graph {
    // Several independent diamonds, a high fan-out root and cross-links.
    // Register children first so index order cannot stand in for topology.
    let rooms = (0..64)
        .step_by(4)
        .flat_map(|i| [(i, i + 1), (i, i + 2), (i + 1, i + 3), (i + 2, i + 3)]);
    let broad = (0..32).step_by(4).map(|i| (64, i));
    Graph::new(
        CachePolicy {
            capacity: 65,
            fresh_for: Duration::from_millis(30),
            ..Default::default()
        },
        (0..65).rev(),
        rooms
            .chain(broad)
            .chain([(32, 40), (33, 42), (34, 44), (42, 45)]),
    )
    .unwrap()
}

#[test]
fn incremental_updates_match_full_planning() {
    let (mut fast, mut full) = (graph(), graph());
    let mut seed = 13_u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    let start = Instant::now();
    let mut jobs = Vec::<(Request<usize>, Request<usize>)>::new();
    let all: Vec<_> = (0..65).collect();
    fast.watch(&all, start).unwrap();
    full.watch(&all, start).unwrap();
    for n in 0..8000 {
        let now = start + Duration::from_millis(n / 10);
        let key = random() % 65;
        match random() % 32 {
            0..=2 => {
                let targets = [key, random() % 65, random() % 65, random() % 65];
                let keys = if n % 4 == 0 { &all[..] } else { &targets[..] };
                fast.watch(keys, now).unwrap();
                for node in &mut full.nodes {
                    node.watched = keys.contains(&node.key);
                }
                full.select_all_inputs(now);
            }
            3 => {
                fast.revalidate(now);
                full.plan(now, None, true);
            }
            4..=9 => {
                assert!(fast.invalidate(&key, now));
                let i = full.index[&key];
                full.nodes[i].invalid = true;
                full.plan(now, None, false);
            }
            10..=16 => {
                // Keep admission identical. Exercise the two planners on
                // the same supplied values and invalidated descendants.
                let value = n as u32;
                if fast.insert(key, value, now).is_ok() {
                    let i = full.index[&key];
                    full.cache.insert(key, value, now).unwrap();
                    for j in full.nodes[i].children.clone() {
                        full.nodes[j].invalid = true;
                    }
                    full.plan(now, Some(i), false);
                }
            }
            17..=24 => {
                let a = fast.request(now);
                let b = full.request(now);
                assert_eq!(a.as_ref().map(Request::key), b.as_ref().map(Request::key));
                if let (Some(a), Some(b)) = (a, b) {
                    jobs.push((a, b));
                }
            }
            _ if !jobs.is_empty() => {
                let (a, b) = jobs.swap_remove(random() % jobs.len());
                assert_eq!(a.cancellation().cancelled(), b.cancellation().cancelled());
                let result = if n % 5 == 0 { Err(()) } else { Ok(n as u32) };
                assert_eq!(
                    fast.apply(a.finish(result), now),
                    full.apply(b.finish(result), now)
                );
            }
            _ => {}
        }
        assert_eq!(fast.ready, full.ready, "step {n}, key {key}");
        for (a, b) in fast.nodes.iter().zip(&full.nodes) {
            assert_eq!(
                (a.needed, a.step, a.waiting),
                (b.needed, b.step, b.waiting),
                "step {n}, key {}, input {key}",
                a.key
            );
            assert!(!a.invalid);
            let x = fast.cache.read(&a.key, now);
            let y = full.cache.read(&a.key, now);
            assert_eq!(
                (x.value, x.stale, x.pending, x.error),
                (y.value, y.stale, y.pending, y.error),
                "step {n}, key {}",
                a.key
            );
        }
    }
}
