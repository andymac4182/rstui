//! Press, drag and release in terminal coordinates.
//!
//! Keep an `Option<Drag<Id>>` in the model. Capture a stable ID on
//! button down. Update the position on motion and use the **release**
//! cell for the final hit test, even after a burst of merged reports.
//! Clear the option on Escape, focus loss, resize or removal of the
//! source. Change the data only after validating the destination.

use rstui_core::{Position, Rect, Size};

/// The result of releasing a captured pointer. Both variants return the
/// original payload by value, without copying or cloning it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DragRelease<T> {
    /// The pointer never crossed its activation threshold.
    Click(T),
    /// A drag ended. The caller checks whether the released cell accepts `T`.
    Drop(T),
}

/// A pointer capture with an optional grip offset and movement threshold.
///
/// Stores the supplied payload inline. Pass an ID to keep the cost of a
/// move independent of the size of a card, channel or other dragged item.
///
/// ```
/// use rstui_core::{Position, Rect};
/// use rstui_widgets::{Drag, DragRelease};
///
/// let card = Rect::new(5, 10, 16, 3);
/// let mut drag = Drag::grab(42, card, Position::new(8, 11)).unwrap();
/// let viewport = Rect::new(0, 0, 80, 24);
/// assert!(drag.move_to(Position::new(27, 6)));
/// assert_eq!(drag.ghost(viewport, card.size()), Rect::new(24, 5, 16, 3));
/// let release = Position::new(28, 7);
/// assert_eq!(drag.finish(release), DragRelease::Drop(42));
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Drag<T> {
    payload: T,
    origin: Position,
    at: Position,
    grip: Position,
    threshold: u16,
    active: bool,
}

impl<T> Drag<T> {
    /// Capture a press, with the preview's top left at the pointer.
    /// Moving by one cell in either axis starts a drag.
    #[must_use]
    pub const fn new(payload: T, at: Position) -> Self {
        Self {
            payload,
            at,
            origin: at,
            grip: Position::new(0, 0),
            threshold: 1,
            active: false,
        }
    }

    /// Capture a press inside `source` and keep its original grip point.
    /// A press outside the source returns `None`.
    #[must_use]
    pub fn grab(payload: T, source: Rect, at: Position) -> Option<Self> {
        if !source.contains(at) {
            return None;
        }
        let mut capture = Self::new(payload, at);
        capture.grip = Position::new(at.x - source.x, at.y - source.y);
        Some(capture)
    }

    /// Set the number of cells required in either axis. Zero activates
    /// immediately. Once active, returning to the origin stays a drag.
    #[must_use]
    pub fn threshold(mut self, cells: u16) -> Self {
        self.threshold = cells;
        self.active |= self.crossed(self.at);
        self
    }

    /// The item captured at the press.
    #[must_use]
    pub const fn payload(&self) -> &T {
        &self.payload
    }

    /// The initial pointer position.
    #[must_use]
    pub const fn origin(&self) -> Position {
        self.origin
    }

    /// The last reported cell, initially the press position.
    #[must_use]
    pub const fn position(&self) -> Position {
        self.at
    }

    /// Whether the drag has activated.
    #[must_use]
    pub const fn is_dragging(&self) -> bool {
        self.active
    }

    fn crossed(&self, at: Position) -> bool {
        self.origin.x.abs_diff(at.x) >= self.threshold
            || self.origin.y.abs_diff(at.y) >= self.threshold
    }

    /// Record the latest absolute position. Returns true when an active
    /// preview needs to be painted at a different cell.
    pub fn move_to(&mut self, at: Position) -> bool {
        if at == self.at {
            return false;
        }
        self.at = at;
        self.active |= self.crossed(at);
        self.active
    }

    /// Use the release cell even when no intervening moves arrived.
    #[must_use]
    pub fn finish(self, at: Position) -> DragRelease<T> {
        if self.active || self.crossed(at) {
            DragRelease::Drop(self.payload)
        } else {
            DragRelease::Click(self.payload)
        }
    }

    /// Position a preview inside `bounds`, preserving the captured grip when
    /// possible. Shrink an oversized preview to fit, keeping the pointer on
    /// the preview even when its dimensions differ from the original item.
    #[must_use]
    pub fn ghost(&self, bounds: Rect, size: Size) -> Rect {
        let width = size.width.min(bounds.width);
        let height = size.height.min(bounds.height);
        let x = self
            .at
            .x
            .saturating_sub(self.grip.x.min(width.saturating_sub(1)));
        let y = self
            .at
            .y
            .saturating_sub(self.grip.y.min(height.saturating_sub(1)));
        Rect::new(
            x.min(bounds.right().saturating_sub(width)).max(bounds.x),
            y.min(bounds.bottom().saturating_sub(height)).max(bounds.y),
            width,
            height,
        )
    }

    /// Suggested signed scroll steps `(columns, rows)` near the viewport's
    /// inside edges. Apply on a fixed cadence so holding still scrolls at
    /// the same speed as a stream of pointer reports. Ignore any axis the
    /// view doesn't scroll. A zero band, inactive drag or pointer outside
    /// the viewport returns zero. The speed increases from one to `band`
    /// cells per tick, capped to half the visible extent on each axis.
    #[must_use]
    pub fn edge_scroll(&self, viewport: Rect, band: u16) -> (i16, i16) {
        if !self.active || !viewport.contains(self.at) || band == 0 {
            return (0, 0);
        }
        let step = |offset: u16, len: u16| {
            let range = band.min(len / 2);
            let to_end = len - offset - 1;
            range.saturating_sub(to_end) as i16 - range.saturating_sub(offset) as i16
        };
        (
            step(self.at.x - viewport.x, viewport.width),
            step(self.at.y - viewport.y, viewport.height),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: Position = Position::new(100, 80);

    #[test]
    fn release_is_authoritative_and_motion_latches() {
        let drag = Drag::new(17, P).threshold(2);
        assert_eq!(drag.finish(Position::new(99, 81)), DragRelease::Click(17));
        assert_eq!(drag.finish(Position::new(98, 80)), DragRelease::Drop(17));
        assert_eq!(drag.finish(Position::new(100, 82)), DragRelease::Drop(17));
        let mut d = drag;
        assert!(!d.move_to(Position::new(101, 81)));
        assert_eq!(d.origin(), P);
        assert_eq!(d.position(), Position::new(101, 81));
        assert!(d.move_to(Position::new(101, 78)));
        assert!(!d.move_to(Position::new(101, 78)));
        assert!(d.move_to(P));
        assert!(d.is_dragging());
        assert_eq!(d.finish(P), DragRelease::Drop(17));
        assert_eq!(drag.threshold(0).finish(P), DragRelease::Drop(17));
    }

    #[test]
    fn gripping_a_clipped_source_and_returning_an_owned_payload() {
        let area = Rect::new(98, 79, 12, 2);
        assert!(Drag::grab(1, area, Position::new(110, 79)).is_none());
        assert!(Drag::grab(1, area, Position::new(98, 81)).is_none());
        let label = String::from("general");
        let id = label.as_ptr();
        let mut d = Drag::grab(label, area, P).unwrap();
        assert_eq!(d.ghost(area, area.size()), area);
        assert!(d.move_to(Position::new(101, 90)));
        let view = Rect::new(20, 30, 100, 100);
        assert_eq!(d.ghost(view, area.size()), Rect::new(99, 89, 12, 2));
        assert_eq!(d.ghost(view, Size::new(1, 1)), Rect::new(101, 90, 1, 1));
        assert_eq!(d.ghost(view, Size::new(200, 200)), view);
        let DragRelease::Drop(text) = d.finish(P) else {
            panic!()
        };
        assert_eq!(text.as_ptr(), id);
    }

    #[test]
    fn edge_scroll_is_bounded_and_independent_of_motion_event_frequency() {
        let view = Rect::new(100, 80, 8, 7);
        let mut d = Drag::new((), P);
        assert_eq!(d.edge_scroll(view, 3), (0, 0));
        d.move_to(Position::new(101, 80));
        assert_eq!(d.edge_scroll(view, 3), (-2, -3));
        d.move_to(Position::new(107, 86));
        assert_eq!(d.edge_scroll(view, 0), (0, 0));
        for _ in 0..32 {
            assert!(!d.move_to(Position::new(107, 86)));
            assert_eq!(d.edge_scroll(view, 3), (3, 3));
            assert_eq!(d.edge_scroll(view, u16::MAX), (4, 3));
        }
        d.move_to(Position::new(104, 83));
        assert_eq!(d.edge_scroll(view, 3), (0, 0));
        d.move_to(Position::new(108, 82));
        assert_eq!(d.edge_scroll(view, 3), (0, 0));
    }

    #[test]
    fn preview_and_edge_scroll_are_total_at_coordinate_limits() {
        let end = u16::MAX;
        let mut d = Drag::new((), Position::new(0, 0)).threshold(0);
        let huge = Rect::new(0, 0, end, end);
        assert_eq!(d.edge_scroll(huge, end), (-32767, -32767));
        d.move_to(Position::new(end - 1, end - 1));
        assert_eq!(d.edge_scroll(huge, end), (32767, 32767));
        let tiny = Rect::new(end - 1, end - 1, 1, 1);
        assert_eq!(d.edge_scroll(tiny, end), (0, 0));
        d.move_to(Position::new(end, end));
        assert_eq!(d.ghost(tiny, huge.size()), tiny);
        let empty = Rect::new(50, 40, 0, 0);
        assert_eq!(d.ghost(empty, huge.size()), empty);
        assert_eq!(d.edge_scroll(empty, end), (0, 0));
    }
}
