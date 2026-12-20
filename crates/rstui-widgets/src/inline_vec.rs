//! Temporary lists for diagram parsing and layout. A normal slice on
//! either side of the inline limit. Longer inputs keep every item.
use std::ops::{Deref, DerefMut};

#[derive(Clone, Debug)]
pub(crate) struct InlineVec<T, const N: usize> {
    items: [T; N],
    len: usize,
    overflow: Vec<T>,
}

impl<T: PartialEq, const N: usize> PartialEq for InlineVec<T, N> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: Eq, const N: usize> Eq for InlineVec<T, N> {}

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
    pub(crate) fn filled(value: T, len: usize) -> Self
    where
        T: Copy,
    {
        if len <= N {
            Self {
                items: [value; N],
                len,
                overflow: Vec::new(),
            }
        } else {
            Self {
                items: [value; N],
                len,
                overflow: vec![value; len],
            }
        }
    }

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

    pub(crate) fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        if self.len < N {
            return Some(std::mem::take(&mut self.items[self.len]));
        }
        let item = self.overflow.pop();
        if self.len == N {
            for (dest, value) in self.items.iter_mut().zip(self.overflow.drain(..)) {
                *dest = value;
            }
        }
        item
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        let mut count = 0;
        for i in 0..self.len {
            if keep(&self[i]) {
                self.swap(count, i);
                count += 1;
            }
        }
        while self.len > count {
            self.pop();
        }
    }

    #[cold]
    fn spill(&mut self) {
        self.overflow.reserve((N * 2).max(4));
        self.overflow
            .extend(self.items.iter_mut().map(std::mem::take));
    }
}

impl<T: Default, const N: usize> Extend<T> for InlineVec<T, N> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        for item in iter {
            self.push(item);
        }
    }
}

impl<'a, T, const N: usize> IntoIterator for &'a InlineVec<T, N> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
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
            rows.retain(|x| x.ends_with('3'));
            expected.retain(|x| x.ends_with('3'));
            assert_eq!(&*rows, &expected);
            while !expected.is_empty() {
                assert_eq!(rows.pop(), expected.pop());
            }
            assert_eq!(rows.pop(), None);
            rows.extend((0..70).map(|i| i.to_string()));
            assert_eq!(rows[68], "68");
        }
        compare::<0>();
        compare::<1>();
        compare::<32>();
    }
}
