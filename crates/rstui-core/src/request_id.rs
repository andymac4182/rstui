//! Allocation-free request identities for reducers and background effects.

use std::num::NonZeroU64;

/// A process-local identity for matching replies to work in progress.
/// Each call to [`Self::next`] creates a distinct ID, even across threads.
/// Keep it with a request and compare it before applying the result. IDs
/// live for one run. Store separate durable keys for replay after restart.
///
/// ```
/// use rstui_core::RequestId;
/// let search = RequestId::next();
/// let replacement = RequestId::next();
/// assert_ne!(Some(search), Some(replacement));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestId(NonZeroU64);
impl RequestId {
    /// Numeric identity for diagnostics or correlation within this
    /// process. Keep the original ticket for completing a request.
    /// Across restarts, use a separate durable key.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// Issue a fresh ID. Panics on exhaustion of the 64-bit counter so a
    /// previously issued ID can never identify a different operation.
    #[must_use]
    pub fn next() -> Self {
        #[cfg(target_has_atomic = "64")]
        let value = {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let mut value = NEXT.load(Ordering::Relaxed);
            loop {
                let next = value.checked_add(1).expect("request identifiers exhausted");
                match NEXT.compare_exchange_weak(value, next, Ordering::Relaxed, Ordering::Relaxed)
                {
                    Ok(id) => break id,
                    Err(current) => value = current,
                }
            }
        };
        #[cfg(not(target_has_atomic = "64"))]
        let value = {
            static NEXT: std::sync::Mutex<u64> = std::sync::Mutex::new(1);
            let mut n = NEXT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let value = *n;
            *n = n.checked_add(1).expect("request identifiers exhausted");
            value
        };
        Self(NonZeroU64::new(value).expect("IDs start at one"))
    }
}

#[cfg(test)]
mod tests {
    use super::RequestId;
    #[test]
    fn independent_workers_issue_distinct_inline_ids() {
        use std::{collections::HashSet, mem::size_of, thread};
        assert_eq!(size_of::<Option<RequestId>>(), size_of::<u64>());
        let handles = (0..8)
            .map(|_| thread::spawn(|| std::array::from_fn::<_, 4096, _>(|_| RequestId::next())))
            .collect::<Vec<_>>();
        let ids: HashSet<_> = handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect();
        assert_eq!(ids.len(), 8 * 4096);
    }
}
