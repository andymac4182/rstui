//! Shared layout for diagrams with a stable declaration order. Rank
//! nodes first, then group their indices, avoiding one heap list per
//! rank (including the empty ranks in cyclic models).
use crate::inline_vec::InlineVec;

/// Positions use the diagram's own coordinates before clipping.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Placed {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
}

/// Longest paths for a DAG. Preserve edge order in the bounded relaxation
/// used for cycles. A graph without any root anchors the first vertex.
pub(super) fn rank(
    n: usize,
    edges: impl Clone + Iterator<Item = (usize, usize)>,
) -> InlineVec<usize, 32> {
    let mut rank = InlineVec::filled(0, n);
    let mut incoming = InlineVec::<_, 32>::filled(false, n);
    let edges = edges.filter(|(from, to)| from != to);
    for (_, to) in edges.clone() {
        incoming[to] = true;
    }
    let has_root = incoming.contains(&false);
    for _ in 0..n {
        let mut changed = false;
        for (from, to) in edges.clone() {
            let next = rank[from] + 1;
            if next > rank[to] && (has_root || to != 0) {
                rank[to] = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    rank
}

/// Boxes on the same level are placed in declaration order. Leave two
/// rows between adjacent levels, including any skipped levels.
pub(super) fn place(
    levels: &[usize],
    gap: i32,
    mut size: impl FnMut(usize) -> (i32, i32),
) -> (InlineVec<Placed, 32>, i32, i32) {
    let mut order: InlineVec<_, 32> = (0..levels.len()).collect();
    order.sort_unstable_by_key(|&i| (levels[i], i));
    let mut boxes = InlineVec::filled(Placed::default(), levels.len());
    let (mut x, mut y) = (0, 0);
    let (mut width, mut height) = (0, 0);
    let mut previous = 0;
    for &i in &order {
        let level = levels[i];
        if level != previous {
            x = 0;
            y = height + 2 * (level - previous) as i32;
            previous = level;
        }
        let (w, h) = size(i);
        boxes[i] = Placed { x, y, w, h };
        width = width.max(x + w);
        height = height.max(y + h);
        x += w + gap;
    }
    (boxes, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gaps_and_order_survive_cycles_and_spill() {
        let levels = rank(4, [(0, 1), (3, 2), (2, 3)].into_iter());
        assert_eq!(*levels, [0, 1, 7, 8]);
        let (boxes, width, height) = place(&levels, 3, |_| (7, 3));
        assert_eq!((width, height), (7, 28));
        assert_eq!(boxes[2].y, 20);
        let (boxes, width, height) = place(&[1; 65], 1, |_| (2, 1));
        assert_eq!(boxes[64].x, 192);
        assert_eq!((width, height), (194, 3));
    }
}
