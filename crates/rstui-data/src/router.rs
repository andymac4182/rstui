//! Guarded, two-stage navigation on top of [`RouteStack`].
//!
//! Keep `Router` in the reducer. Stage an action, run the same guard on
//! redirects, then preload the [`Router::target`] with a [`crate::ResourceCache`]
//! or [`crate::QueryGraph`]. Commit only once the destination can open.
//! A newer navigation supersedes every earlier ticket. Pass app context
//! to the guard through its closure. History contains only committed screens.
//!
//! ```
//! use rstui_data::{Guard, Location, Navigation, RouteAction, RouteStack, Router};
//! let history = RouteStack::new(Location::new("rooms", 18), 8.try_into().unwrap());
//! let mut app = Router::new(history);
//! let open = RouteAction::Push(Location::new("builds", 0));
//! let Navigation::Loading(id) = app.navigate(open, |_, _| Guard::Allow)
//!     else { unreachable!() };
//! assert_eq!(app.current().route, "rooms");
//! assert_eq!(app.target().unwrap().route, "builds");
//! assert!(app.commit(id));
//! assert_eq!(app.history().previous().unwrap().state, 18);
//! ```

use crate::{Location, RouteStack};
use rstui_runtime::RequestId;

/// A request to open a new screen or revisit a history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteAction<R, S = ()> {
    /// Append a screen and clear forward history on commit.
    Push(Location<R, S>),
    /// Replace the current screen in place.
    Replace(Location<R, S>),
    /// Return to the preceding screen.
    Back,
    /// Restore the most recently popped screen.
    Forward,
}

/// Decision made before a destination becomes eligible for loading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Guard<R, S = ()> {
    /// The destination can load.
    Allow,
    /// Ask for confirmation, e.g. before leaving an unsaved form.
    Confirm,
    /// Leave the current screen and history unchanged.
    Deny,
    /// Check a different destination. When travelling through history,
    /// replace the visited entry on arrival and keep the return path.
    Redirect(Location<R, S>),
}

/// Identity of one confirmation prompt or load. Never persist tickets.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct RouteTicket(RequestId);

/// Current navigation phase or the outcome of a rejected action.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[must_use]
pub enum Navigation {
    /// There is no outstanding navigation.
    Idle,
    /// There is no previous or next entry in this direction.
    Unavailable,
    /// A guard refused the request.
    Denied,
    /// More than 16 redirects on one action. History remains unchanged.
    RedirectLoop,
    /// The guard must run again with updated context.
    Confirm(RouteTicket),
    /// Preload the target, then call [`Router::commit`] with this ticket.
    /// A screen with no loader can commit immediately.
    Loading(RouteTicket),
}

#[derive(Debug, Copy, Clone)]
enum Direction {
    Push,
    Replace,
    Back,
    Forward,
}

#[derive(Debug)]
struct Pending<R, S> {
    direction: Direction,
    destination: Option<Location<R, S>>,
    redirects: u8,
}
impl<R, S> Pending<R, S> {
    fn target<'a>(&'a self, history: &'a RouteStack<R, S>) -> Option<&'a Location<R, S>> {
        self.destination.as_ref().or_else(|| match self.direction {
            Direction::Back => history.previous(),
            Direction::Forward => history.next(),
            _ => None,
        })
    }
}

/// A typed navigation controller with at most one staged action. Neither
/// history traversal nor guard checks require cloning routes or view state.
#[derive(Debug)]
pub struct Router<R, S = ()> {
    stack: RouteStack<R, S>,
    pending: Option<Pending<R, S>>,
    phase: Navigation,
}

impl<R, S> Router<R, S> {
    /// Attach to a new or restored stack.
    #[must_use]
    pub fn new(stack: RouteStack<R, S>) -> Self {
        Self {
            stack,
            pending: None,
            phase: Navigation::Idle,
        }
    }
    /// Committed entries, suitable for persistence.
    #[must_use]
    pub fn history(&self) -> &RouteStack<R, S> {
        &self.stack
    }
    /// Detach the stack, discarding any pending navigation.
    #[must_use]
    pub fn into_history(self) -> RouteStack<R, S> {
        self.stack
    }
    /// The active screen throughout confirmation and loading.
    #[must_use]
    pub fn current(&self) -> &Location<R, S> {
        self.stack.current()
    }
    /// Record scroll, selection or focus in the outgoing entry. If a
    /// change invalidates a guard, cancel or restart pending work too.
    pub fn state_mut(&mut self) -> &mut S {
        self.stack.state_mut()
    }
    /// The candidate screen while confirming or loading.
    #[must_use]
    pub fn target(&self) -> Option<&Location<R, S>> {
        self.pending.as_ref()?.target(&self.stack)
    }
    /// Outstanding work. Rejections return directly from [`Self::navigate`]
    /// or [`Self::resume`] and leave the router idle.
    pub fn phase(&self) -> Navigation {
        self.phase
    }

    /// Supersede any prior action. Every redirect is checked before a
    /// load starts. Denial and missing history do not alter the stack.
    pub fn navigate(
        &mut self,
        action: RouteAction<R, S>,
        guard: impl FnMut(&Location<R, S>, &Location<R, S>) -> Guard<R, S>,
    ) -> Navigation {
        let (direction, destination) = match action {
            RouteAction::Push(dest) => (Direction::Push, Some(dest)),
            RouteAction::Replace(dest) => (Direction::Replace, Some(dest)),
            RouteAction::Back => (Direction::Back, None),
            RouteAction::Forward => (Direction::Forward, None),
        };
        self.stage(
            Pending {
                direction,
                destination,
                redirects: 0,
            },
            guard,
        )
    }

    fn stage(
        &mut self,
        mut proposal: Pending<R, S>,
        mut guard: impl FnMut(&Location<R, S>, &Location<R, S>) -> Guard<R, S>,
    ) -> Navigation {
        self.phase = Navigation::Idle;
        self.pending = None;
        let phase = loop {
            let Some(dest) = proposal.target(&self.stack) else {
                return Navigation::Unavailable;
            };
            match guard(self.current(), dest) {
                Guard::Deny => return Navigation::Denied,
                Guard::Allow => break Navigation::Loading(RouteTicket(RequestId::next())),
                Guard::Confirm => break Navigation::Confirm(RouteTicket(RequestId::next())),
                Guard::Redirect(dest) => {
                    if proposal.redirects >= 16 {
                        return Navigation::RedirectLoop;
                    }
                    proposal.redirects += 1;
                    proposal.destination = Some(dest);
                }
            }
        };
        self.pending = Some(proposal);
        self.phase = phase;
        phase
    }
    /// Recheck after a confirmation or a change in context. Produces a
    /// fresh ticket if more work remains. Stale responses return `None`.
    #[must_use]
    pub fn resume(
        &mut self,
        ticket: RouteTicket,
        guard: impl FnMut(&Location<R, S>, &Location<R, S>) -> Guard<R, S>,
    ) -> Option<Navigation> {
        if self.phase != Navigation::Confirm(ticket) {
            return None;
        }
        let proposal = self.pending.take()?;
        Some(self.stage(proposal, guard))
    }
    /// Abandon a prompt or failed load. A stale ticket has no effect.
    pub fn cancel(&mut self, ticket: RouteTicket) -> bool {
        if self.phase != Navigation::Confirm(ticket) && self.phase != Navigation::Loading(ticket) {
            return false;
        }
        self.pending = None;
        self.phase = Navigation::Idle;
        true
    }
    /// Commit a successfully loaded screen exactly once. Rejected or
    /// superseded tickets cannot change either direction of history.
    #[must_use]
    pub fn commit(&mut self, ticket: RouteTicket) -> bool {
        if self.phase != Navigation::Loading(ticket) {
            return false;
        }
        let pending = self.pending.take().expect("loading has a target");
        self.phase = Navigation::Idle;
        match pending.direction {
            Direction::Push => self
                .stack
                .push(pending.destination.expect("pushed destination")),
            Direction::Replace => {
                self.stack
                    .replace(pending.destination.expect("replacement"));
            }
            Direction::Back | Direction::Forward => {
                let moved = match pending.direction {
                    Direction::Back => self.stack.back(),
                    _ => self.stack.forward(),
                };
                debug_assert!(moved);
                if let Some(dest) = pending.destination {
                    self.stack.replace(dest);
                }
            }
        }
        true
    }
}
