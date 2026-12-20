//! Exact ranks for short input histories. A ring of original values and
//! a sorted multiset share one allocation. The latter fits within 4 KiB
//! for the 256-sample gallery. Larger windows use the indexed tree.
use crate::session::{Aggregate, INLINE, Ranks, duration, mean, nearest_rank};
use std::time::Duration;

#[derive(Debug)]
pub(super) enum Distribution {
    Sorted {
        entries: Vec<u128>,
        cap: usize,
        sum: u128,
    },
    Tree(Ranks),
}

impl Distribution {
    pub(super) fn with_capacity(cap: usize) -> Self {
        // A one-element tree is already a single slot, with no traversal.
        if !(2..=INLINE).contains(&cap) {
            return Self::Tree(Ranks::with_capacity(cap));
        }
        let mut entries = Vec::with_capacity(2 * cap);
        entries.resize(cap, 0);
        Self::Sorted {
            entries,
            cap,
            sum: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        match self {
            Self::Tree(tree) => tree.clear(),
            Self::Sorted { entries, cap, sum } => {
                entries.truncate(*cap);
                entries.fill(0);
                *sum = 0;
            }
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Tree(tree) => tree.len(),
            Self::Sorted { entries, cap, .. } => entries.len() - cap,
        }
    }

    pub(super) fn replace(&mut self, index: usize, value: Option<Duration>) {
        match self {
            Self::Tree(tree) => tree.replace(index, value),
            Self::Sorted { entries, cap, sum } => {
                // Reserve zero for a missing flush. Even Duration::MAX
                // times INLINE fits in a u128 nanosecond sum.
                let value = value.map_or(0, |d| d.as_nanos() + 1);
                debug_assert!(index < *cap);
                let old = entries[index];
                if old == value {
                    return;
                }
                entries[index] = value;
                *sum = *sum - old + value;
                let start = *cap;
                let sorted = &mut entries[start..];
                let from = (old != 0).then(|| sorted.binary_search(&old).unwrap());
                let to = (value != 0).then(|| sorted.partition_point(|e| *e < value));
                // The insertion point is in the old sorted slice.
                // Sliding right consumes the gap left by the previous
                // entry. Any occurrence of an equal key will do.
                match (from, to) {
                    (Some(i), Some(j)) if j > i => {
                        sorted.copy_within(i + 1..j, i);
                        sorted[j - 1] = value;
                    }
                    (Some(i), Some(j)) => {
                        sorted.copy_within(j..i, j + 1);
                        sorted[j] = value;
                    }
                    (Some(i), None) => {
                        entries.remove(start + i);
                    }
                    (None, Some(j)) => entries.insert(start + j, value),
                    (None, None) => unreachable!(),
                }
            }
        }
    }

    pub(super) fn aggregate(&self) -> Aggregate {
        match self {
            Self::Tree(tree) => tree.aggregate(),
            Self::Sorted { entries, cap, sum } => {
                let sorted = &entries[*cap..];
                let n = sorted.len();
                if n == 0 {
                    return Aggregate::default();
                }
                let at = |i: usize| duration(sorted[i] - 1);
                Aggregate {
                    min: at(0),
                    median: at((n - 1) / 2),
                    p95: at(nearest_rank(95, n)),
                    p99: at(nearest_rank(99, n)),
                    max: at(n - 1),
                    // Undo the +1 bias on every present sample.
                    mean: mean(*sum - n as u128, n),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::aggregate;

    #[test]
    fn replacements_match_fresh_sort_across_both_window_sizes() {
        for cap in [1, 2, 3, 17, 127, INLINE - 1, INLINE, INLINE + 1] {
            let mut index = Distribution::with_capacity(cap);
            for n in [3 * cap + 11, cap + 1] {
                let mut slots = vec![None; cap];
                assert_eq!(index.aggregate(), Aggregate::default());
                for i in 0..n {
                    let k = (i as u64).wrapping_mul(0x985c_8f5e_a223_a011) >> 32;
                    let value = match k % 11 {
                        0..=2 => None,
                        3 => Some(Duration::ZERO),
                        4 => Some(Duration::MAX),
                        5..=7 => Some(Duration::from_nanos(42)),
                        _ => Some(Duration::from_nanos(k)),
                    };
                    index.replace(i % cap, value);
                    slots[i % cap] = value;
                    let mut sorted = slots.iter().copied().flatten().collect::<Vec<_>>();
                    assert_eq!(index.len(), sorted.len());
                    assert_eq!(
                        index.aggregate(),
                        aggregate(&mut sorted),
                        "cap {cap}, replace {i}"
                    );
                }
                index.clear();
                assert_eq!(index.len(), 0);
                assert_eq!(index.aggregate(), Aggregate::default());
            }
        }
    }
}
