//! The rail paint and hit test share one window. A pointer capture
//! contains only a room ID. A pin never copies or moves its history.

use super::{CapturedRoom, Chat, Mode};
use rstui_core::{MouseButton::Left, MouseEvent, MouseEventKind, Position, Rect};
use rstui_widgets::{Drag, DragRelease};

pub(super) const PIN_WIDTH: u16 = 180;

pub(super) fn rail_width(width: u16) -> u16 {
    if width >= 72 { 24 } else { 0 }
}

pub(super) fn divider(width: u16) -> u16 {
    let rail = rail_width(width);
    rail + (width - rail) / 2
}

pub(super) fn pin_target(area: Rect) -> Rect {
    if area.width < PIN_WIDTH || area.height < 9 {
        return Rect::ZERO;
    }
    let mid = divider(area.width);
    Rect::new(area.x + mid, area.y + 1, area.width - mid, area.height - 3)
}

#[derive(Clone, Copy)]
pub(super) struct Rail {
    pub first: usize,
    pub selected: usize,
    pub count: usize,
    pub rows: Rect,
}

impl Chat {
    pub(super) fn rail(&self, area: Rect) -> Rail {
        let (selected, count) = if self.mode == Mode::Search {
            (self.selected, self.matches.len())
        } else {
            (self.active, self.channels.len())
        };
        let height = usize::from(area.height.saturating_sub(5));
        let first = selected
            .saturating_sub(height / 2)
            .min(count.saturating_sub(height));
        let rows = if area.height >= 9 {
            Rect::new(
                area.x,
                area.y + 4,
                rail_width(area.width),
                height.min(count) as u16,
            )
        } else {
            Rect::ZERO
        };
        Rail {
            first,
            selected,
            count,
            rows,
        }
    }

    pub(super) fn room_at(&self, index: usize) -> usize {
        if self.mode == Mode::Search {
            self.matches[index]
        } else {
            index
        }
    }

    fn hit_room(&self, at: Position) -> Option<usize> {
        let rail = self.rail(self.viewport.get());
        rail.rows
            .contains(at)
            .then(|| self.room_at(rail.first + usize::from(at.y - rail.rows.y)))
    }

    pub(super) fn pointer(&mut self, mouse: MouseEvent) {
        use MouseEventKind::{Down, Drag as Move, Up};
        let at = mouse.position;
        if self
            .drag
            .is_some_and(|d| d.payload().area != self.viewport.get())
        {
            self.drag = None;
        }
        match mouse.kind {
            Down(Left) => {
                self.drag = self.hit_room(at).map(|id| {
                    Drag::new(
                        CapturedRoom {
                            id,
                            area: self.viewport.get(),
                        },
                        at,
                    )
                    .threshold(2)
                });
            }
            Move(Left) => {
                if let Some(drag) = &mut self.drag {
                    drag.move_to(at);
                }
            }
            Up(Left) => {
                let Some(capture) = self.drag.take() else {
                    return;
                };
                match capture.finish(at) {
                    DragRelease::Click(CapturedRoom { id, .. })
                        if self.hit_room(at) == Some(id) =>
                    {
                        self.open(id)
                    }
                    DragRelease::Drop(CapturedRoom { id, .. })
                        if pin_target(self.viewport.get()).contains(at) =>
                    {
                        self.pinned = Some(id);
                        self.mode = Mode::Browse;
                        self.draft.clear();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Replay five full draws while keeping the message stream live. The
/// first two channels take turns being active and rooms 2 and 3 take
/// turns being pinned, so each release changes the visible transcript.
/// In hot mode a message scrolls the active pane on every step,
/// including when the dragged label obscures part of the text.
pub(super) fn playback<const HOT: bool>(chat: &mut Chat, step: u32) {
    use super::{App, BATCH, Event, KeyModifiers, Msg};
    use MouseEventKind::{Down, Drag as Move, Up};
    if HOT {
        chat.hot_batch(step);
    } else {
        let _ = chat.update(Msg::Batch(BATCH));
    }
    let area = chat.viewport.get();
    let target = pin_target(area);
    assert!(!target.is_empty(), "channel drag requires at least 180×9");
    let phase = (step / 5) % 2;
    let id = 2 + phase as usize;
    let active = 1 - phase as usize;
    let mut send = |kind, x, y| {
        let m = MouseEvent::new(kind, Position::new(x, y), KeyModifiers::NONE);
        let msg = chat.on_event(Event::Mouse(m)).expect("pointer captured");
        let _ = chat.update(msg);
    };
    let end = target.x + target.width / 2;
    let y = target.y + target.height / 2;
    match step % 5 {
        0 => send(Down(Left), 5, 4 + id as u16),
        1 => send(Move(Left), 64, y),
        2 => send(Move(Left), end, y),
        3 => {
            send(Up(Left), end, y);
            assert_eq!(chat.pinned, Some(id));
        }
        _ => {
            send(Down(Left), 5, 4 + active as u16);
            send(Up(Left), 5, 4 + active as u16);
            assert_eq!(chat.active, active);
        }
    }
}
