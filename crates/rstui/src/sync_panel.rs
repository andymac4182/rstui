//! Presentation mapping for the durable queue.

use crate::{
    data::{CheckpointFailure, SyncFailure, SyncQueue},
    widgets::{SyncPhase, SyncStatus},
};
use std::time::Instant;

/// Build a borrowed status panel for a durable queue.
/// The caller chooses a short, safe explanation. A local checkpoint error
/// takes priority over a delivery error since it blocks all further work.
#[must_use]
pub fn sync_status<'a, K, T, E>(
    queue: &SyncQueue<K, T, E>,
    now: Instant,
    detail: &'a str,
) -> SyncStatus<'a> {
    let pending = queue.queue();
    let phase = if let Some(failed) = queue.checkpoint_failure() {
        match failed {
            CheckpointFailure::Retry => SyncPhase::SaveFailed,
            CheckpointFailure::Reload => SyncPhase::Reload,
        }
    } else if queue.confirmation().is_some() {
        SyncPhase::ConfirmDiscard
    } else if queue.saving() {
        SyncPhase::Saving
    } else if pending.in_flight() {
        SyncPhase::Sending
    } else if !queue.online() {
        SyncPhase::Offline
    } else if let Some(due) = queue.deadline() {
        let left = due.saturating_duration_since(now);
        let seconds = left
            .as_secs()
            .saturating_add(u64::from(left.subsec_nanos() != 0));
        SyncPhase::Waiting(seconds)
    } else if let Some(failure) = queue.failure() {
        match failure {
            SyncFailure::Conflict(_) => SyncPhase::Conflict,
            _ => SyncPhase::Failed,
        }
    } else if pending.is_empty() && !queue.dirty() {
        SyncPhase::Clean
    } else {
        SyncPhase::Queued
    };
    SyncStatus::new(phase, pending.len())
        .attempts(pending.pending().next().map_or(0, |m| m.attempts))
        .detail(detail)
}
