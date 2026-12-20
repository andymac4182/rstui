//! Shared participant geometry for Mermaid sequence diagrams and ZenUML.
//! A message spanning several lifelines needs a share of its label
//! width in each intervening gap.
use crate::inline_vec::InlineVec;

pub(super) const PAD: i32 = 1;
pub(super) const FRAG_PAD: i32 = 4;
const MIN_GAP: i32 = 8;

pub(super) struct Cols {
    pub(super) center: InlineVec<i32, 24>,
    pub(super) left: InlineVec<i32, 24>,
    pub(super) box_w: InlineVec<i32, 24>,
    pub(super) width: i32,
}

impl Cols {
    pub(super) fn new<'a>(
        labels: &[&str],
        messages: impl Iterator<Item = (usize, usize, &'a str)>,
    ) -> Self {
        let mut box_w: InlineVec<_, 24> = labels
            .iter()
            .map(|l| (l.chars().count() as i32 + 2 * PAD + 2).max(5))
            .collect();
        if box_w.is_empty() {
            box_w.push(5);
        }
        let mut gaps = InlineVec::<_, 24>::filled(MIN_GAP, box_w.len() - 1);
        for (from, to, text) in messages {
            if from == to {
                continue;
            }
            let (lo, hi) = (from.min(to), from.max(to));
            let share = (text.chars().count() as i32 + 4) / (hi - lo) as i32 + MIN_GAP;
            for gap in &mut gaps[lo..hi] {
                *gap = (*gap).max(share);
            }
        }
        let mut center = InlineVec::default();
        let mut left = InlineVec::default();
        let mut cx = box_w[0] / 2;
        for (i, &width) in box_w.iter().enumerate() {
            center.push(cx);
            left.push(cx - width / 2);
            if let Some(&gap) = gaps.get(i) {
                cx += width / 2 + gap + box_w[i + 1] / 2;
            }
        }
        let last = box_w[box_w.len() - 1];
        let width = cx + last / 2 + last % 2;
        Self {
            center,
            left,
            box_w,
            width,
        }
    }
}
