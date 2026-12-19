//! Optional persistence of selected, committed query results.

use super::{Entry, ResourceCache, Stamp};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeSeq};
use std::{
    hash::Hash,
    time::{Duration, Instant, SystemTime},
};

/// A matched pair of clock readings for query persistence. An application
/// can pass fixed times to reproduce the effects of a restart in tests.
#[derive(Clone, Copy, Debug)]
pub struct CacheTime {
    /// For freshness and inactivity within this process.
    pub instant: Instant,
    /// For the elapsed time between saving and restoring a snapshot.
    pub wall: SystemTime,
}
impl CacheTime {
    /// Capture both readings together.
    #[must_use]
    pub fn now() -> Self {
        Self {
            instant: Instant::now(),
            wall: SystemTime::now(),
        }
    }
}

/// Query results read from a [document](crate::Document) or JSON stream.
/// Pass them to [ResourceCache::hydrate]. This type does not expose a
/// debug representation, since the payload can contain private data.
#[derive(Serialize, Deserialize)]
pub struct CacheSnapshot<K, V> {
    scope: String,
    saved: SystemTime,
    rows: Vec<Row<K, V>>,
}

impl<K, V> CacheSnapshot<K, V> {
    /// Number of committed entries before applying policy or capacity limits.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// Drop entries that the current application no longer recognizes.
    /// This runs before capacity selection and does not clone any data.
    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        self.rows.retain(|Row(k, v, _, _)| keep(k, v));
    }

    /// Whether the saved filter selected any results.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

// The on-disk row is [key, value, age_ns, idle_ns]. Keep durations
// exact at normal scales and avoid repeating field names thousands of
// times. A null age means stale. Saturate after roughly 584 years.
#[derive(Serialize, Deserialize)]
struct Row<K, V>(K, V, Option<u64>, u64);

pub(super) fn nanos(d: Duration) -> u64 {
    d.as_nanos().min(u128::from(u64::MAX)) as u64
}

/// The outcome of restoring query data. A rejected snapshot never changes
/// the cache. The reason is available without disclosing keys or values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[must_use]
pub enum Hydration {
    /// Number of new entries. Local entries and jobs always take precedence.
    Restored(usize),
    /// The saved scope differs from the active one.
    WrongScope,
    /// The snapshot reached its maximum allowed age.
    Expired,
    /// The wall clock precedes the saved timestamp.
    ClockReversed,
}

#[derive(Serialize)]
struct Export<'a, T> {
    scope: &'a str,
    saved: SystemTime,
    rows: T,
}

struct Results<'a, K, V, E, F> {
    cache: &'a ResourceCache<K, V, E>,
    now: Option<Instant>,
    include: F,
}

impl<K: Serialize, V: Serialize, E, F: Fn(&K, &V) -> bool> Serialize for Results<'_, K, V, E, F> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        for (key, entry) in &self.cache.entries {
            let Some(value) = entry.committed() else {
                continue;
            };
            if !(self.include)(key, value) {
                continue;
            }
            if let Some(now) = self.now {
                let age = entry
                    .updated
                    .filter(|stamp| stamp.at <= now)
                    .map(|stamp| stamp.age(now))
                    .filter(|&age| age < self.cache.policy.fresh_for)
                    .map(nanos);
                let idle = nanos(entry.used.age(now));
                seq.serialize_element(&Row(key, value, age, idle))?;
            } else {
                seq.serialize_element(&(key, value))?;
            }
        }
        seq.end()
    }
}

impl<K: Eq + Hash + Clone, V, E> ResourceCache<K, V, E> {
    /// Serialize selected committed pairs without cloning. The encoded
    /// sequence has the same shape as [Self::snapshot] and loads as a
    /// `Vec<(K, V)>` for [Self::restore]. Restored pairs start stale.
    /// Use [Self::dehydrate] to include age and scope information.
    #[must_use]
    pub fn snapshot_ref<'a>(&'a self, include: impl Fn(&K, &V) -> bool + 'a) -> impl Serialize + 'a
    where
        K: Serialize,
        V: Serialize,
    {
        Results {
            cache: self,
            now: None,
            include,
        }
    }

    /// Borrow committed values to serialize directly into a JSON writer or a
    /// [document](crate::DocumentRevision::save). No key or value is cloned.
    /// Use an explicit inclusion predicate to exclude transient or private data.
    /// The scope identifies the dataset, for example an account and query version.
    /// It is a cache label and provides no access control.
    ///
    /// Use [Self::snapshot] if a worker needs an owned copy of the pairs.
    /// To move bytes to a worker without duplicating each value, serialize
    /// this view to a reusable byte vector in the reducer and save it with
    /// [crate::DocumentRevision::save_json].
    #[must_use]
    pub fn dehydrate<'a>(
        &'a self,
        scope: &'a str,
        at: CacheTime,
        include: impl Fn(&K, &V) -> bool + 'a,
    ) -> impl Serialize + 'a
    where
        K: Serialize,
        V: Serialize,
    {
        Export {
            scope,
            saved: at.wall,
            rows: Results {
                cache: self,
                now: Some(at.instant),
                include,
            },
        }
    }

    /// Restore selected results, using the current policy for expiration.
    /// Time away from the application counts towards both freshness and idle
    /// eviction, including across a system restart. Entries that were stale
    /// when saved remain stale. Rows that have reached
    /// `retain_for` are skipped. Most recently used rows get priority.
    ///
    /// `max_age` applies to the snapshot as a whole. Use a separate scope or
    /// document version when changing the meaning of a query key.
    pub fn hydrate(
        &mut self,
        snapshot: CacheSnapshot<K, V>,
        scope: &str,
        at: CacheTime,
        max_age: Duration,
    ) -> Hydration {
        self.hydrate_where(snapshot, scope, at, max_age, |_| true, false)
    }

    pub(crate) fn hydrate_where(
        &mut self,
        mut snapshot: CacheSnapshot<K, V>,
        scope: &str,
        at: CacheTime,
        max_age: Duration,
        include: impl Fn(&K) -> bool,
        stale: bool,
    ) -> Hydration {
        if snapshot.scope != scope {
            return Hydration::WrongScope;
        }
        let Ok(elapsed) = at.wall.duration_since(snapshot.saved) else {
            return Hydration::ClockReversed;
        };
        if elapsed >= max_age {
            return Hydration::Expired;
        }
        let available = self.policy.capacity.saturating_sub(self.len());
        if available == 0 {
            return Hydration::Restored(0);
        }
        if snapshot.rows.len() > available {
            snapshot
                .rows
                .sort_unstable_by_key(|Row(_, _, _, idle)| *idle);
        }
        let mut count = 0;
        for Row(key, value, age, idle) in snapshot.rows {
            if count == available {
                break;
            }
            let idle = Duration::from_nanos(idle).saturating_add(elapsed);
            if idle >= self.policy.retain_for || !include(&key) {
                continue;
            }
            if let indexmap::map::Entry::Vacant(slot) = self.entries.entry(key) {
                let updated = if stale {
                    None
                } else {
                    age.map(Duration::from_nanos)
                        .map(|age| Stamp::restored(at.instant, age.saturating_add(elapsed)))
                };
                let i = slot.index();
                slot.insert(Entry {
                    value: Some(value),
                    updated,
                    used: Stamp::restored(at.instant, idle),
                    ..Entry::empty(at.instant)
                });
                self.replay(i);
                count += 1;
            }
        }
        Hydration::Restored(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entries_older_than_this_uptime_still_age_and_sort_across_loads() {
        let start = Instant::now();
        let earlier = Stamp {
            at: start,
            prior_ns: 10_000_000_000,
        };
        let now = start + Duration::from_secs(2);
        let later = Stamp {
            at: now,
            prior_ns: 9_000_000_000,
        };
        assert_eq!(earlier.age(now), Duration::from_secs(12));
        assert!(earlier.compare(later).is_lt());
        assert!(later.compare(Stamp::new(start)).is_lt());
        assert!(Stamp::new(start).compare(earlier).is_gt());
        assert!(
            earlier
                .compare(Stamp {
                    at: now,
                    prior_ns: 12_000_000_000
                })
                .is_eq()
        );
    }
}
