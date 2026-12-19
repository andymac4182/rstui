use super::{Collection, SecondaryIndex};
use std::{borrow::Borrow, hash::Hash};

/// Chain indexed joins on any iterator. Each operation is lazy and
/// preserves the order of the left input. Window the input before a join
/// when the viewport counts left rows. For one-to-many joins, matching
/// children also retain their source order.
///
/// ```
/// use rstui_data::{Collection, JoinByKey, SecondaryIndex};
/// let rooms: Collection<_, _> = [(1, "general"), (2, "ops")].into_iter().collect();
/// let people: Collection<_, _> = [(9, "Lin")].into_iter().collect();
/// let messages: Collection<_, _> = [(7, (1, 9)), (8, (1, 6))].into_iter().collect();
/// let mut by_room = SecondaryIndex::default();
/// by_room.refresh(&messages, |_, post| post.0);
/// let result = rooms.rows().iter()
///     .join_many(&by_room, &messages, |room| room.0)
///     .left_join(&people, |(_, (_, post))| post.1)
///     .map(|((room, _), author)| (room.1, author.copied().unwrap_or("?")));
/// assert!(result.eq([("general", "Lin"), ("general", "?")]));
/// ```
pub trait JoinByKey: Iterator + Sized {
    /// Look up one related value per row, retaining rows that have no match.
    fn left_join<K, V, Q>(
        self,
        right: &Collection<K, V>,
        mut key: impl FnMut(&Self::Item) -> Q,
    ) -> impl Iterator<Item = (Self::Item, Option<&V>)>
    where
        K: Eq + Hash + Clone,
        Q: Borrow<K>,
    {
        self.map(move |item| {
            let value = right.get(key(&item).borrow());
            (item, value)
        })
    }

    /// Emit only rows whose foreign key exists in the right collection.
    fn inner_join<K, V, Q>(
        self,
        right: &Collection<K, V>,
        mut key: impl FnMut(&Self::Item) -> Q,
    ) -> impl Iterator<Item = (Self::Item, &V)>
    where
        K: Eq + Hash + Clone,
        Q: Borrow<K>,
    {
        self.filter_map(move |item| {
            let value = right.get(key(&item).borrow())?;
            Some((item, value))
        })
    }

    /// Expand a borrowed row once for each matching child. Stale indices
    /// return no matches. Use [`SecondaryIndex::rows`] directly to count
    /// children while keeping parents with no children.
    fn join_many<'a, G, K, V, Q>(
        self,
        index: &'a SecondaryIndex<G>,
        right: &'a Collection<K, V>,
        mut group: impl FnMut(&Self::Item) -> Q,
    ) -> impl Iterator<Item = (Self::Item, (&'a K, &'a V))>
    where
        Self::Item: Copy,
        G: Eq + Hash + Clone,
        Q: Borrow<G>,
    {
        self.flat_map(move |item| {
            index
                .rows(right, group(&item).borrow())
                .map(move |row| (item, row))
        })
    }
}

impl<I: Iterator> JoinByKey for I {}
