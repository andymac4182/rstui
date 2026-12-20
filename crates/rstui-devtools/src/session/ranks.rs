//! Exact sliding order statistics. The raw sample's physical ring slot
//! doubles as a node handle, so replacement never needs a search by age,
//! an allocation, or a free list. Equal times sort by slot.
use super::{Aggregate, mean, nearest_rank};
use std::time::Duration;

// Zero is a sentinel with height and count zero. Every physical ring
// slot i maps to i+1. Each rotation changes at most two child links.
type Slot = u32;

#[derive(Clone, Copy, Default, Debug)]
struct Node {
    key: Duration,
    child: [Slot; 2],
    count: u32,
    height: u8,
}

#[derive(Clone, Debug)]
pub(super) struct Ranks {
    nodes: Vec<Node>,
    root: Slot,
    sum: u128,
}

impl Ranks {
    pub(super) fn with_capacity(cap: usize) -> Self {
        assert!(cap < Slot::MAX as usize);
        let mut nodes = Vec::with_capacity(cap + 1);
        nodes.push(Node::default());
        Self {
            nodes,
            root: 0,
            sum: 0,
        }
    }

    /// Remove the previous sample in this slot before attaching its replacement.
    /// An omitted sample, e.g. input latency for a timer, leaves a vacant slot.
    pub(super) fn replace(&mut self, index: usize, value: Option<Duration>) {
        let slot = (index + 1) as Slot;
        if self.nodes.len() == index + 1 {
            self.nodes.push(Node::default());
        } else if self.nodes[index + 1].height != 0 {
            let old = self.nodes[index + 1].key;
            if value == Some(old) {
                return;
            }
            self.root = self.remove(self.root, slot);
            self.sum -= old.as_nanos();
            self.nodes[index + 1] = Node::default();
        }
        if let Some(key) = value {
            self.nodes[index + 1] = Node {
                key,
                child: [0; 2],
                count: 1,
                height: 1,
            };
            self.sum += key.as_nanos();
            self.root = self.insert(self.root, slot);
        }
    }

    pub(super) fn clear(&mut self) {
        self.nodes.truncate(1);
        self.root = 0;
        self.sum = 0;
    }

    fn refresh(&mut self, i: Slot) {
        let [l, r] = self.nodes[i as usize].child;
        let height = 1 + self.nodes[l as usize]
            .height
            .max(self.nodes[r as usize].height);
        let count = 1 + self.nodes[l as usize].count + self.nodes[r as usize].count;
        self.nodes[i as usize].height = height;
        self.nodes[i as usize].count = count;
    }

    // Promote the child on the given side, preserving in-order traversal.
    fn rotate(&mut self, i: Slot, side: usize) -> Slot {
        let pivot = self.nodes[i as usize].child[side];
        self.nodes[i as usize].child[side] = self.nodes[pivot as usize].child[1 - side];
        self.nodes[pivot as usize].child[1 - side] = i;
        self.refresh(i);
        self.refresh(pivot);
        pivot
    }

    fn balance(&mut self, i: Slot) -> Slot {
        let children = self.nodes[i as usize].child;
        let [left, right] = children.map(|x| self.nodes[x as usize].height);
        if left.abs_diff(right) <= 1 {
            self.refresh(i);
            return i;
        }
        let heavy = usize::from(left < right);
        let child = children[heavy];
        let heights = self.nodes[child as usize]
            .child
            .map(|x| self.nodes[x as usize].height);
        if heights[heavy] < heights[1 - heavy] {
            self.nodes[i as usize].child[heavy] = self.rotate(child, 1 - heavy);
        }
        self.rotate(i, heavy)
    }

    fn side(&self, i: Slot, slot: Slot) -> usize {
        usize::from((self.nodes[slot as usize].key, slot) > (self.nodes[i as usize].key, i))
    }

    fn insert(&mut self, i: Slot, slot: Slot) -> Slot {
        if i == 0 {
            return slot;
        }
        let direction = self.side(i, slot);
        let next = self.nodes[i as usize].child[direction];
        self.nodes[i as usize].child[direction] = self.insert(next, slot);
        self.balance(i)
    }

    /// Detach the minimum, returning the remaining subtree and the detached node.
    fn take_first(&mut self, i: Slot) -> (Slot, Slot) {
        let [left, right] = self.nodes[i as usize].child;
        if left == 0 {
            return (right, i);
        }
        let (rest, first) = self.take_first(left);
        self.nodes[i as usize].child[0] = rest;
        (self.balance(i), first)
    }

    fn remove(&mut self, i: Slot, slot: Slot) -> Slot {
        debug_assert_ne!(i, 0);
        if i != slot {
            let direction = self.side(i, slot);
            let next = self.nodes[i as usize].child[direction];
            self.nodes[i as usize].child[direction] = self.remove(next, slot);
            return self.balance(i);
        }
        let [left, right] = self.nodes[i as usize].child;
        if left == 0 {
            return right;
        }
        if right == 0 {
            return left;
        }
        let (rest, first) = self.take_first(right);
        self.nodes[first as usize].child = [left, rest];
        self.balance(first)
    }

    fn at(&self, mut rank: usize) -> Duration {
        let mut node = self.root;
        loop {
            debug_assert_ne!(node, 0);
            let current = &self.nodes[node as usize];
            let [left, right] = current.child;
            let index = self.nodes[left as usize].count as usize;
            match rank.cmp(&index) {
                std::cmp::Ordering::Less => node = left,
                std::cmp::Ordering::Equal => return current.key,
                std::cmp::Ordering::Greater => {
                    rank -= index + 1;
                    node = right;
                }
            }
        }
    }

    pub(super) fn len(&self) -> usize {
        self.nodes[self.root as usize].count as usize
    }

    pub(super) fn aggregate(&self) -> Aggregate {
        let n = self.len();
        if n == 0 {
            return Aggregate::default();
        }
        Aggregate {
            min: self.at(0),
            median: self.at((n - 1) / 2),
            p95: self.at(nearest_rank(95, n)),
            p99: self.at(nearest_rank(99, n)),
            max: self.at(n - 1),
            mean: mean(self.sum, n),
        }
    }
}
