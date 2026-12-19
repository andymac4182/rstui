//! Compress prepared cell ownership into row runs shared by painting and picking.
use rstui_core::{Position, Rect};

#[derive(Debug, Clone, Default)]
pub(super) struct RegionMap {
    runs: Vec<(Rect, usize)>,
}

impl RegionMap {
    pub fn clear(&mut self) {
        self.runs.clear();
    }

    pub fn prepare(&mut self, rect: Rect, mut owner: impl FnMut(Position) -> Option<usize>) {
        self.clear();
        for y in rect.y..rect.bottom() {
            let mut start = rect.x;
            let mut used = None;
            for x in rect.x..rect.right() {
                let current = owner(Position::new(x, y));
                if current != used {
                    if let Some(id) = used {
                        self.runs.push((Rect::new(start, y, x - start, 1), id));
                    }
                    start = x;
                    used = current;
                }
            }
            if let Some(id) = used {
                self.runs
                    .push((Rect::new(start, y, rect.right() - start, 1), id));
            }
        }
    }

    pub fn hit_test(&self, p: Position) -> Option<usize> {
        let i = self.runs.partition_point(|(r, _)| (r.y, r.x) <= (p.y, p.x));
        let &(r, id) = self.runs.get(i.checked_sub(1)?)?;
        r.contains(p).then_some(id)
    }

    pub fn runs(&self) -> &[(Rect, usize)] {
        &self.runs
    }
}
