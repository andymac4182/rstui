//! Temporary layout rows and indices. Common-sized collections stay on the
//! stack. Larger inputs spill to a contiguous vector with no size limit.

use std::ops::{Deref, DerefMut};

const CAPACITY: usize = 16;

#[derive(Debug)]
pub(crate) enum Scratch<T> {
    Local([T; CAPACITY], usize),
    Heap(Vec<T>),
}

impl<T: Copy> Scratch<T> {
    pub(crate) fn filled(value: T, n: usize) -> Self {
        if n <= CAPACITY {
            Self::Local([value; CAPACITY], n)
        } else {
            Self::Heap(vec![value; n])
        }
    }

    pub(crate) fn clear(&mut self) {
        match self {
            Self::Local(_, n) => *n = 0,
            Self::Heap(v) => v.clear(),
        }
    }

    pub(crate) fn push(&mut self, value: T) {
        match self {
            Self::Local(data, n) if *n < CAPACITY => {
                data[*n] = value;
                *n += 1;
            }
            Self::Local(data, _) => {
                let mut v = Vec::with_capacity(2 * CAPACITY);
                v.extend_from_slice(data);
                v.push(value);
                *self = Self::Heap(v);
            }
            Self::Heap(v) => v.push(value),
        }
    }
}

impl<T: Copy + Default> Default for Scratch<T> {
    fn default() -> Self {
        Self::filled(T::default(), 0)
    }
}

impl<T: Copy + Default> FromIterator<T> for Scratch<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let iter = iter.into_iter();
        if iter.size_hint().0 > CAPACITY {
            return Self::Heap(iter.collect());
        }
        let mut result = Self::default();
        for item in iter {
            result.push(item);
        }
        result
    }
}

impl<T> Deref for Scratch<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Self::Local(data, n) => &data[..*n],
            Self::Heap(v) => v,
        }
    }
}

impl<T> DerefMut for Scratch<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        match self {
            Self::Local(data, n) => &mut data[..*n],
            Self::Heap(v) => v,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_order_through_unknown_length_spills_and_reuse() {
        for n in [0, 1, CAPACITY, CAPACITY + 1, 500] {
            let mut data: Scratch<usize> = (0..n).filter(|_| true).collect();
            assert!(data.iter().copied().eq(0..n));
            data.clear();
            data.push(n);
            assert_eq!(&*data, &[n]);
        }
    }
}
