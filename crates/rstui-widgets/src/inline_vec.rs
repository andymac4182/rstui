//! Temporary lists for diagram parsing and layout. A normal slice on
//! either side of the inline limit. Longer inputs keep every item.
use std::ops::{Deref, DerefMut};

pub(crate) struct InlineVec<T, const N: usize> {
    items: [T; N],
    len: usize,
    overflow: Vec<T>,
}

impl<T: Default, const N: usize> Default for InlineVec<T, N> {
    fn default() -> Self {
        Self {
            items: std::array::from_fn(|_| T::default()),
            len: 0,
            overflow: Vec::new(),
        }
    }
}

impl<T: Default, const N: usize> InlineVec<T, N> {
    pub(crate) fn push(&mut self, item: T) {
        if self.len < N {
            self.items[self.len] = item;
        } else {
            if self.len == N {
                self.spill();
            }
            self.overflow.push(item);
        }
        self.len += 1;
    }

    #[cold]
    fn spill(&mut self) {
        self.overflow.reserve((N * 2).max(4));
        self.overflow
            .extend(self.items.iter_mut().map(std::mem::take));
    }
}

impl<T: Default, const N: usize> FromIterator<T> for InlineVec<T, N> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut out = Self::default();
        for item in items {
            out.push(item);
        }
        out
    }
}

impl<T, const N: usize> Deref for InlineVec<T, N> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        if self.len <= N {
            &self.items[..self.len]
        } else {
            &self.overflow
        }
    }
}

impl<T, const N: usize> DerefMut for InlineVec<T, N> {
    fn deref_mut(&mut self) -> &mut [T] {
        if self.len <= N {
            &mut self.items[..self.len]
        } else {
            &mut self.overflow
        }
    }
}

#[cfg(test)]
mod tests {
    use super::InlineVec;
    #[test]
    fn spill_moves_the_inline_prefix_once() {
        fn compare<const N: usize>() {
            let mut rows = InlineVec::<String, N>::default();
            let mut expected = Vec::new();
            for i in 0..67 {
                rows.push(i.to_string());
                expected.push(i.to_string());
                rows[0].push('!');
                expected[0].push('!');
                assert_eq!(&*rows, &expected);
                assert_eq!(rows.overflow.is_empty(), i < N);
            }
        }
        compare::<0>();
        compare::<1>();
        compare::<32>();
    }
}
