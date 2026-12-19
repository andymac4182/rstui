//! Typed navigation with bounded back/forward history. Keep the route
//! (including search parameters) and a view's selection, scroll and focus
//! together. Persist the stack as ordinary application state.

use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, num::NonZeroUsize};

/// A typed route plus its restorable per-entry view state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location<R, S = ()> {
    /// Screen identity and parameters.
    pub route: R,
    /// Local focus, selection or scroll position.
    pub state: S,
}
impl<R, S> Location<R, S> {
    /// A route and its initial view state.
    #[must_use]
    pub fn new(route: R, state: S) -> Self {
        Self { route, state }
    }
}

/// History with one active location and at most `capacity - 1` other locations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "History<R,S>")]
pub struct RouteStack<R, S = ()> {
    back: VecDeque<Location<R, S>>,
    current: Location<R, S>,
    forward: Vec<Location<R, S>>,
    capacity: NonZeroUsize,
}
#[derive(Deserialize)]
struct History<R, S> {
    back: VecDeque<Location<R, S>>,
    current: Location<R, S>,
    forward: Vec<Location<R, S>>,
    capacity: NonZeroUsize,
}
impl<R, S> TryFrom<History<R, S>> for RouteStack<R, S> {
    type Error = &'static str;
    fn try_from(h: History<R, S>) -> Result<Self, Self::Error> {
        if h.back.len().saturating_add(h.forward.len()) >= h.capacity.get() {
            return Err("history exceeds capacity");
        }
        Ok(Self {
            back: h.back,
            current: h.current,
            forward: h.forward,
            capacity: h.capacity,
        })
    }
}
impl<R, S> RouteStack<R, S> {
    /// Start on the given screen. Capacity includes the current entry.
    #[must_use]
    pub fn new(home: Location<R, S>, capacity: NonZeroUsize) -> Self {
        Self {
            current: home,
            capacity,
            back: VecDeque::new(),
            forward: Vec::new(),
        }
    }
    /// Screen and local state to display.
    #[must_use]
    pub fn current(&self) -> &Location<R, S> {
        &self.current
    }
    /// Edit the current screen state without creating a history entry.
    pub fn state_mut(&mut self) -> &mut S {
        &mut self.current.state
    }
    /// Number of previous locations retained in history.
    #[must_use]
    pub fn back_len(&self) -> usize {
        self.back.len()
    }
    /// Number of later locations currently reachable by going forward.
    #[must_use]
    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }
    /// Target of [`Self::back`]. Inspect it before allowing navigation.
    #[must_use]
    pub fn previous(&self) -> Option<&Location<R, S>> {
        self.back.back()
    }
    /// Target of [`Self::forward`].
    #[must_use]
    pub fn next(&self) -> Option<&Location<R, S>> {
        self.forward.last()
    }
    /// Visit a screen, dropping forward history and evicting old entries.
    pub fn push(&mut self, next: Location<R, S>) {
        self.forward.clear();
        let old = self.replace(next);
        if self.capacity.get() > 1 {
            if self.back.len() == self.capacity.get() - 1 {
                self.back.pop_front();
            }
            self.back.push_back(old);
        }
    }
    /// Check unsaved changes or access rules before mutating history.
    /// The guard may redirect to a different destination or return an error.
    pub fn try_push<E>(
        &mut self,
        next: Location<R, S>,
        guard: impl FnOnce(&Location<R, S>, Location<R, S>) -> Result<Location<R, S>, E>,
    ) -> Result<(), E> {
        let next = guard(&self.current, next)?;
        self.push(next);
        Ok(())
    }
    /// Redirect in place, keeping both directions of history intact.
    pub fn replace(&mut self, next: Location<R, S>) -> Location<R, S> {
        std::mem::replace(&mut self.current, next)
    }
    /// Restore the preceding screen and its state.
    pub fn back(&mut self) -> bool {
        let Some(dest) = self.back.pop_back() else {
            return false;
        };
        let old = self.replace(dest);
        self.forward.push(old);
        true
    }
    /// Revisit the most recently popped screen and its state.
    pub fn forward(&mut self) -> bool {
        let Some(dest) = self.forward.pop() else {
            return false;
        };
        let old = self.replace(dest);
        self.back.push_back(old);
        true
    }
    /// Keep the current destination and discard all prior navigation.
    pub fn clear_history(&mut self) {
        self.back.clear();
        self.forward.clear();
    }
}
