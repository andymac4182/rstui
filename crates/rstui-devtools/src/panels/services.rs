use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_data::{
    CheckpointFailure, Location, Navigation, PacerStats, PageLoader, PageTarget, RouteStack,
    Router, SyncFailure, SyncQueue, pages::Direction,
};

/// Adjacent route matches, current destination and outstanding navigation.
/// Stored local state, parameters and ticket identities are never formatted.
pub struct RoutePanel<'a, R, S = ()> {
    history: &'a RouteStack<R, S>,
    target: Option<&'a Location<R, S>>,
    phase: Navigation,
    label: fn(&R) -> &str,
}

impl<'a, R, S> RoutePanel<'a, R, S> {
    /// Supply a safe display name for each route, such as a pattern
    /// without substituted parameters.
    #[must_use]
    pub fn new(router: &'a Router<R, S>, label: fn(&R) -> &str) -> Self {
        Self {
            history: router.history(),
            target: router.target(),
            phase: router.phase(),
            label,
        }
    }
    /// Inspect an unguarded stack without a pending destination.
    #[must_use]
    pub fn history(history: &'a RouteStack<R, S>, label: fn(&R) -> &str) -> Self {
        Self {
            history,
            target: None,
            phase: Navigation::Idle,
            label,
        }
    }
    fn entry(&self, index: usize) -> (&'static str, Option<&Location<R, S>>) {
        match index {
            0 => ("Current", Some(self.history.current())),
            1 => ("Previous", self.history.previous()),
            2 => ("Next", self.history.next()),
            _ => ("Target", self.target),
        }
    }
    fn phase(&self) -> &'static str {
        match self.phase {
            Navigation::Idle => "idle",
            Navigation::Unavailable => "unavailable",
            Navigation::Denied => "denied",
            Navigation::RedirectLoop => "redirect loop",
            Navigation::Confirm(_) => "confirmation",
            Navigation::Loading(_) => "preload",
        }
    }
}

impl<R, S> InspectorPanel for RoutePanel<'_, R, S> {
    fn title(&self) -> &str {
        "Routes"
    }
    fn len(&self) -> usize {
        4
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let (slot, route) = self.entry(index);
        let text = route.map_or("—", |l| (self.label)(&l.route));
        row.write(format_args!("{slot}  {text}"));
        if index == 3 {
            row.write(format_args!("  {}", self.phase()));
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let (slot, route) = self.entry(index);
        fields.field("Position", slot);
        fields.field("Match", route.map_or("—", |l| (self.label)(&l.route)));
        fields.field("Navigation", self.phase());
        fields.field("Back entries", self.history.back_len());
        fields.field("Forward entries", self.history.forward_len());
    }
}

fn page(index: usize) -> PageTarget {
    [PageTarget::First, PageTarget::Before, PageTarget::After][index]
}

/// Load and error states for the initial, earlier and later pages.
/// Values, cursors and error messages stay private.
impl<T, C, E> InspectorPanel for PageLoader<T, C, E> {
    fn title(&self) -> &str {
        "Pages"
    }
    fn len(&self) -> usize {
        3
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let target = page(index);
        let state = if self.loading(target) {
            "loading"
        } else if self.error(target).is_some() {
            "failed"
        } else {
            "idle"
        };
        row.write(format_args!("{target:?}  {state}"));
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let target = page(index);
        fields.field("Request", format_args!("{target:?}"));
        fields.field("Loading", self.loading(target));
        fields.field("Has error", self.error(target).is_some());
        fields.field("Pages", self.pages().page_count());
        fields.field("Rows", self.pages().len());
        fields.field(
            "Has previous",
            self.pages().cursor(Direction::Before).is_some(),
        );
        fields.field("Has next", self.pages().cursor(Direction::After).is_some());
    }
}

/// Counters from [`rstui_data::Pacer::stats`] grouped by current queue
/// depth, rate controls and worker outcomes.
impl InspectorPanel for PacerStats {
    fn title(&self) -> &str {
        "Pacer"
    }
    fn len(&self) -> usize {
        3
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        match index {
            0 => row.write(format_args!(
                "Queue  {} pending  {} running",
                self.pending, self.running
            )),
            1 => row.write(format_args!(
                "Limits  {} throttled  {} rejected",
                self.throttled, self.rejected
            )),
            _ => row.write(format_args!(
                "Workers  {} started  {} retries",
                self.started, self.retries
            )),
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        match index {
            0 => {
                fields.field("Pending", self.pending);
                fields.field("Running", self.running);
                fields.field("Cooling", self.cooling);
                fields.field("Coalesced", self.coalesced);
            }
            1 => {
                fields.field("Throttled", self.throttled);
                fields.field("Rate limited", self.rate_limited);
                fields.field("Rejected", self.rejected);
            }
            _ => {
                fields.field("Started", self.started);
                fields.field("Retries", self.retries);
                fields.field("Cancelled", self.cancelled);
                fields.field("Stale replies", self.stale);
            }
        }
    }
}

fn delivery<E>(failure: Option<&SyncFailure<E>>) -> &'static str {
    match failure {
        None => "none",
        Some(SyncFailure::Transient(_)) => "transient",
        Some(SyncFailure::Conflict(_)) => "conflict",
        Some(SyncFailure::Rejected(_)) => "rejected",
    }
}

/// Queue depth and status of delivery and local storage. Never displays
/// the operation, durable key or server response.
impl<K, T, E> InspectorPanel for SyncQueue<K, T, E> {
    fn title(&self) -> &str {
        "Sync"
    }
    fn len(&self) -> usize {
        3
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        match index {
            0 => {
                let state = if self.online() { "online" } else { "offline" };
                row.write(format_args!(
                    "Queue  {} changes  {state}",
                    self.queue().len()
                ));
            }
            1 => {
                let state = if self.queue().in_flight() {
                    "running"
                } else if self.failure().is_some() {
                    delivery(self.failure())
                } else {
                    "idle"
                };
                row.write(format_args!("Delivery  {state}"));
            }
            _ => {
                let state = match self.checkpoint_failure() {
                    Some(CheckpointFailure::Retry) => "retry",
                    Some(CheckpointFailure::Reload) => "reload",
                    None if self.saving() => "saving",
                    None if self.dirty() => "dirty",
                    None => "saved",
                };
                row.write(format_args!("Checkpoint  {state}"));
            }
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        match index {
            0 => {
                fields.field("Pending", self.queue().len());
                fields.field("Online", self.online());
                fields.field("Can close", self.can_close());
                if let Some(edit) = self.queue().pending().next() {
                    fields.field("First attempts", edit.attempts);
                }
            }
            1 => {
                fields.field("In flight", self.queue().in_flight());
                fields.field("Failure", delivery(self.failure()));
                fields.field("Retry pending", self.deadline().is_some());
                fields.field("Confirm discard", self.confirmation().is_some());
            }
            _ => {
                fields.field("Saving", self.saving());
                fields.field("Dirty", self.dirty());
                if let Some(failure) = self.checkpoint_failure() {
                    fields.field("Recovery", format_args!("{failure:?}"));
                }
            }
        }
    }
}
