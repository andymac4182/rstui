//! Ticket identities shared by field validation, submission and option loads.
//! No per-request heap allocation and no reuse when a field is recreated.

use std::num::NonZeroU64;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RequestId(NonZeroU64);
impl RequestId {
    pub(crate) fn next() -> Self {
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
