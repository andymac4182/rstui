//! Temporary layout rows and indices. Common-sized collections stay on the
//! stack. Larger inputs spill to a contiguous vector with no size limit.

use std::{
    cell::RefCell,
    ops::{Deref, DerefMut},
    rc::Rc,
};

const NORMAL: usize = 16;
pub(crate) type Scratch<T> = Inline<T, NORMAL>;

#[derive(Debug)]
pub(crate) enum Inline<T: 'static, const CAPACITY: usize> {
    Local([T; CAPACITY], usize),
    Heap(Spill<T>),
}

// Charts can hold several simultaneous arrays of the same type. Return
// each allocation to its originating render scope, even on early return.
#[derive(Debug)]
pub(crate) struct Spill<T> {
    values: Vec<T>,
    pool: Option<Rc<RefCell<Pool<T>>>>,
}

#[derive(Debug)]
struct Pool<T> {
    buffers: Vec<Vec<T>>,
    bytes: usize,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self {
            buffers: Vec::new(),
            bytes: 0,
        }
    }
}

impl<T: 'static> Spill<T> {
    fn new(capacity: usize) -> Self {
        let pool = crate::RenderCache::resource::<RefCell<Pool<T>>>();
        let values = pool
            .as_ref()
            .and_then(|pool| {
                let mut pool = pool.borrow_mut();
                let slot = pool
                    .buffers
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| {
                        if v.capacity() >= capacity {
                            (false, v.capacity())
                        } else {
                            (true, capacity - v.capacity())
                        }
                    })?
                    .0;
                let value = pool.buffers.swap_remove(slot);
                pool.bytes -= value.capacity() * size_of::<T>();
                Some(value)
            })
            .unwrap_or_default();
        let mut spill = Self { values, pool };
        spill.values.reserve(capacity);
        spill
    }
}

impl<T> Drop for Spill<T> {
    fn drop(&mut self) {
        const STORAGE_LIMIT: usize = 4 * 1024 * 1024;
        let Some(pool) = &self.pool else {
            return;
        };
        let mut pool = pool.borrow_mut();
        let bytes = self.values.capacity() * size_of::<T>();
        if pool.buffers.len() < 8 && bytes <= STORAGE_LIMIT - pool.bytes {
            self.values.clear();
            pool.buffers.push(std::mem::take(&mut self.values));
            pool.bytes += bytes;
        }
    }
}

impl<T: Copy, const CAPACITY: usize> Inline<T, CAPACITY> {
    pub(crate) fn filled(value: T, n: usize) -> Self {
        if n <= CAPACITY {
            Self::Local([value; CAPACITY], n)
        } else {
            let mut spill = Spill::new(n);
            spill.values.resize(n, value);
            Self::Heap(spill)
        }
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        match self {
            Self::Local(_, n) => *n = 0,
            Self::Heap(v) => v.values.clear(),
        }
    }

    pub(crate) fn extend_from_slice(&mut self, values: &[T]) {
        match self {
            Self::Local(data, n) if values.len() <= CAPACITY - *n => {
                data[*n..*n + values.len()].copy_from_slice(values);
                *n += values.len();
            }
            Self::Local(data, n) => {
                let mut v = Spill::new((2 * CAPACITY).max(*n + values.len()));
                v.values.extend_from_slice(&data[..*n]);
                v.values.extend_from_slice(values);
                *self = Self::Heap(v);
            }
            Self::Heap(v) => v.values.extend_from_slice(values),
        }
    }

    pub(crate) fn push(&mut self, value: T) {
        match self {
            Self::Local(data, n) if *n < CAPACITY => {
                data[*n] = value;
                *n += 1;
            }
            Self::Local(data, _) => {
                let mut v = Spill::new(2 * CAPACITY);
                v.values.extend_from_slice(data);
                v.values.push(value);
                *self = Self::Heap(v);
            }
            Self::Heap(v) => v.values.push(value),
        }
    }
}

impl<T: Copy + Default, const CAPACITY: usize> Default for Inline<T, CAPACITY> {
    fn default() -> Self {
        Self::filled(T::default(), 0)
    }
}

impl<T: Copy + Default, const CAPACITY: usize> FromIterator<T> for Inline<T, CAPACITY> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let iter = iter.into_iter();
        if iter.size_hint().0 > CAPACITY {
            let mut v = Spill::new(iter.size_hint().0);
            v.values.extend(iter);
            return Self::Heap(v);
        }
        let mut result = Self::default();
        for item in iter {
            result.push(item);
        }
        result
    }
}

impl<T, const CAPACITY: usize> Deref for Inline<T, CAPACITY> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Self::Local(data, n) => &data[..*n],
            Self::Heap(v) => &v.values,
        }
    }
}

impl<T, const CAPACITY: usize> DerefMut for Inline<T, CAPACITY> {
    fn deref_mut(&mut self) -> &mut [T] {
        match self {
            Self::Local(data, n) => &mut data[..*n],
            Self::Heap(v) => &mut v.values,
        }
    }
}

/// A table, hit test and grid use exactly the core divider. Keep tiny
/// projections entirely local without a render-cache lookup.
pub(crate) fn axis(
    direction: rstui_core::Direction,
    area: rstui_core::Rect,
    spacing: u16,
    constraints: impl ExactSizeIterator<Item = rstui_core::Constraint>,
) -> Scratch<rstui_core::Rect> {
    let mut rects = Scratch::filled(rstui_core::Rect::ZERO, constraints.len());
    let count = rects.len();
    let mut slots = rects.iter_mut();
    let solve = |space: &mut rstui_core::LayoutScratch| {
        space.for_each_rect(direction, area, spacing, constraints, |r| {
            if let Some(slot) = slots.next() {
                *slot = r;
            }
        });
    };
    if count <= NORMAL {
        solve(&mut rstui_core::LayoutScratch::default());
    } else {
        crate::RenderCache::with_scratch(solve);
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_multiple_live_arrays_in_the_same_scope_only() {
        let mut cache = crate::RenderCache::new();
        let (small, large) = cache.scope(|| {
            let a = Scratch::filled(42_u32, 64);
            let b = Scratch::filled(19_u32, 1024);
            (a.as_ptr(), b.as_ptr())
        });
        cache.scope(|| {
            let c: Scratch<_> = (0..512_u32).collect();
            let d = Scratch::filled(0_u32, 48);
            assert_eq!(c.as_ptr(), large);
            assert_eq!(d.as_ptr(), small);
            assert!(d.iter().all(|n| *n == 0));
            assert!(c.iter().copied().eq(0..512));
        });
    }

    #[test]
    fn preserves_order_through_unknown_length_spills_and_reuse() {
        for n in [0, 1, NORMAL, NORMAL + 1, 500] {
            let mut data: Scratch<usize> = (0..n).filter(|_| true).collect();
            assert!(data.iter().copied().eq(0..n));
            data.clear();
            data.push(n);
            assert_eq!(&*data, &[n]);
        }
    }
}
