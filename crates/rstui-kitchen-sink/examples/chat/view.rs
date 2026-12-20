//! Project only the visible channel and history windows into the frame.

use super::pointer::{self, PIN_WIDTH};
use super::{Chat, Mode, PaneKey, RATE, USERS};
use rstui_core::{Buffer, Cell, Color, Modifier, Position, Rect, Size, Style};
use rstui_runtime::Frame;
use std::fmt::{Arguments, Write};

const BACK: Color = Color::Rgb(17, 21, 32);
const RAIL: Color = Color::Rgb(26, 31, 47);
const SELECTED: Color = Color::Rgb(51, 58, 91);
const INK: Color = Color::Rgb(222, 227, 243);
const MUTED: Color = Color::Rgb(146, 157, 189);
const MINT: Color = Color::Rgb(108, 230, 192);
const LILAC: Color = Color::Rgb(188, 164, 255);
const PEACH: Color = Color::Rgb(255, 181, 140);
const BLUE: Color = Color::Rgb(114, 196, 252);

fn fg(color: Color) -> Style {
    Style::new().fg(color)
}

fn emph(color: Color) -> Style {
    fg(color).add_modifier(Modifier::BOLD)
}

// Keep the cells under the label. A transcript may scroll while a
// channel is being dragged across either pane or their divider.
const LABEL_WIDTH: usize = 24;

// Keep the no-clipping proof in copy_posts tied to the text layout.
const INSET: u16 = 2;
const BODY_COLUMN: u16 = 17;
const RIGHT_PAD: u16 = 1;

pub(super) struct Underlay {
    rect: Rect,
    cells: [Cell; LABEL_WIDTH],
}

impl Underlay {
    // Copying a previous frame also copies its drag label. Restore only
    // the part inside the copied source at its new row. The two halves
    // may move independently, or one may no longer be visible.
    fn restore(&self, frame: &mut Frame<'_>, source: Rect, dest_y: u16) {
        let part = self.rect.intersection(source);
        if part.is_empty() {
            return;
        }
        let offset = usize::from(part.x - self.rect.x);
        let y = dest_y + (part.y - source.y);
        frame
            .buffer_mut()
            .row_slice_mut(y, part.x..part.right())
            .copy_from_slice(&self.cells[offset..offset + usize::from(part.width)]);
    }
}

// In browse mode, the channel names, order, prompt and controls are
// stable under these inputs. Live counts are handled separately. Search
// results and the compose cursor always take the general paint path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Controls {
    area: Rect,
    active: usize,
    first: usize,
    count: usize,
    drag: Option<usize>,
    pinned: Option<usize>,
    paused: bool,
}

struct Canvas<'a> {
    buf: &'a mut Buffer,
    scratch: &'a mut String,
    area: Rect,
}

impl Canvas<'_> {
    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, bg: Color) {
        self.buf.fill_region(
            Rect::new(self.area.x + x, self.area.y + y, w, h),
            Cell { bg, ..Cell::EMPTY },
        );
    }

    fn put(&mut self, x: u16, y: u16, width: u16, style: Style, args: Arguments<'_>) {
        let text = if let Some(s) = args.as_str() {
            s
        } else {
            self.scratch.clear();
            let _ = self.scratch.write_fmt(args);
            self.scratch.as_str()
        };
        let start = self.area.left().saturating_add(x);
        let end = start.saturating_add(width).min(self.area.right());
        let row = self.buf.row_slice_mut(self.area.y + y, start..end);
        for (cell, ch) in row.iter_mut().zip(text.chars()) {
            cell.symbol = if ch.is_control() { ' ' } else { ch };
            cell.apply_style(style);
        }
    }
}

pub(super) fn draw(app: &Chat, frame: &mut Frame<'_>) {
    let area = frame.area();
    app.viewport.set(area);
    let covered = app.label.take();
    let (w, h) = (area.width, area.height);
    if area.is_empty() {
        app.controls.set(None);
        app.pane.set(None);
        return;
    }
    let mut scratch = app.scratch.borrow_mut();
    if w < 42 || h < 9 {
        let mut c = Canvas {
            buf: frame.buffer_mut(),
            scratch: &mut scratch,
            area,
        };
        app.controls.set(None);
        app.pane.set(None);
        c.fill(0, 0, w, h, BACK);
        c.put(
            0,
            0,
            w,
            fg(INK),
            format_args!("Chat needs 42×9 cells · q quits"),
        );
        return;
    }
    let window = app.rail(area);
    let rail = window.rows.width;
    let searching = app.mode == Mode::Search;
    let preview = if searching {
        app.matches.get(app.selected).copied()
    } else {
        Some(app.active)
    };
    let x = rail + 2;
    let width = w - x - 1;
    let pinned = app
        .pinned
        .filter(|id| w >= PIN_WIDTH && Some(*id) != preview);
    let target = pointer::pin_target(area);
    // Present the largest opaque layer first. The terminal can restore
    // just the modified tiles before we repaint the surrounding controls.
    let divider = if pinned.is_some() {
        pointer::divider(w)
    } else {
        w
    };
    let whole = Rect::new(area.x + rail, area.y + 1, w - rail, h - 3);
    let panes = [
        Rect::new(whole.x, whole.y, divider - rail, whole.height),
        Rect::new(area.x + divider, whole.y, w - divider, whole.height),
    ];
    let pinned_here = w >= PIN_WIDTH && app.pinned.is_some() && pinned.is_none();
    let keys = [0, 1].map(|index| {
        [preview, pinned][index].map(|id| PaneKey {
            active: id,
            last: app.history.channel(id).back().map(|p| p.id),
            scroll: if index == 0 && id == app.active {
                app.scroll
            } else {
                0
            },
            area: panes[index],
            hint: index == 0 && pinned_here,
        })
    });
    // A timer or delivery can redraw the resized terminal before
    // crossterm delivers the resize event to the reducer.
    let captured = app.drag.filter(|d| d.payload().area == area);
    let overlay = captured.filter(|d| d.is_dragging() && !target.is_empty());
    let previous = app.pane.replace(Some(keys)).unwrap_or([None; 2]);
    let controls = (app.mode == Mode::Browse && app.draft.is_empty()).then(|| Controls {
        area,
        active: app.active,
        first: window.first,
        count: window.count,
        drag: captured.map(|d| d.payload().id),
        pinned: app.pinned,
        paused: app.paused,
    });
    let old = app
        .controls
        .replace(controls.map(|key| (key, app.received)));
    let same = preview.is_some() && previous == keys;
    // The room list can survive a click, capture, pin or release. Its
    // rows keep the same room IDs while the visible window is unchanged.
    // Only the old and new highlights and changed badges need repainting.
    let rail_keys = old
        .map(|(key, _)| key)
        .zip(controls)
        .filter(|(before, now)| {
            previous[0].is_some()
                && before.area == now.area
                && before.first == now.first
                && before.count == now.count
        });
    // Reuse the backing cells for the untouched part of a wide pane.
    // Repairing the previous frame and sliding its ink can each touch
    // one strip, so prefer a single full-width blit on narrow screens.
    let ink = INSET + BODY_COLUMN + u16::from(app.drawn_bytes.get());
    // For a single pane, a terminal that only scrolls whole rows
    // benefits from an exact match all the way to the right edge.
    // Doing the large copy first also lets the renderer skip clearing
    // the cells it is about to replace.
    let row_scroll = frame.prefers_full_row_scroll();
    let full_rows = !same && pinned.is_none() && row_scroll;
    let shifted = if full_rows {
        previous[0]
            .zip(keys[0])
            .map(|(a, b)| copy_posts(app, frame, a, b, covered.as_ref(), None))
    } else {
        None
    };
    // If both panes advance, let the row writer look for a common
    // scroll across the divider. With one side fixed, retain its cells.
    let rolling = !same
        && !full_rows
        && (!row_scroll || previous[0] == keys[0] || previous[1] == keys[1])
        && previous[0].zip(keys[0]).is_some_and(|(a, b)| {
            a.active == b.active
                && a.area == b.area
                && a.scroll == 0
                && b.scroll == 0
                && b.area.width > ink * 2
        });
    let keep_all = (same || rolling) && rail_keys.is_some() && frame.reuse_region(area);
    let restored = same && (keep_all || frame.reuse_region(whole));
    let keep_controls = keep_all && rail_keys.is_some_and(|(before, now)| before == now);
    // A new post may scroll one or both transcripts. Reuse the channel
    // list independently so a hot room does not force 115 label layouts.
    let keep_rail = keep_all
        || (rail_keys.is_some()
            && rail != 0
            && frame.reuse_region(Rect::new(area.x, area.y + 1, rail, h - 2)));
    // Remove the old drag label from the stationary padding too. A
    // second copy below can independently move the part over the posts.
    if keep_all || restored {
        if let Some(old) = &covered {
            old.restore(frame, whole, whole.y);
        }
    }

    let mut c = Canvas {
        buf: frame.buffer_mut(),
        scratch: &mut scratch,
        area,
    };
    if !keep_controls {
        c.fill(0, 0, w, 1, RAIL);
        c.put(1, 0, 20, emph(MINT), format_args!("✦  Campfire"));
        if w >= 72 {
            c.put(
                rail + 2,
                0,
                w - rail - 22,
                fg(MUTED),
                format_args!("Local simulation  ·  {RATE} msg/s"),
            );
        }
        let count = window.count;
        if rail != 0 && !keep_rail {
            c.fill(0, 1, rail, h - 2, RAIL);
            c.put(
                1,
                2,
                rail - 2,
                emph(MUTED),
                format_args!(
                    "{}  {count}",
                    if searching { "RESULTS" } else { "CHANNELS" }
                ),
            );
        }

        c.fill(0, h - 1, w, 1, BACK);
        c.fill(rail, h - 2, w - rail, 1, SELECTED);
        let prompt = match app.mode {
            Mode::Browse => "Enter to write a message",
            Mode::Search => "Find",
            Mode::Compose => "You",
        };
        let cursor = if app.mode == Mode::Browse { "" } else { "▏" };
        let available = usize::from(width).saturating_sub(prompt.len() + 5);
        let start = app
            .draft
            .char_indices()
            .rev()
            .nth(available)
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        c.put(
            x,
            h - 2,
            width,
            emph(MINT),
            format_args!("› {prompt}  {}{cursor}", &app.draft[start..]),
        );
        let hint = match app.mode {
            _ if captured.is_some() && !target.is_empty() => {
                "Drag to the right half to pin    Release over the same row to open    Esc cancel"
            }
            Mode::Browse if w >= PIN_WIDTH && app.pinned.is_some() => {
                "/ find    ↑↓ channels    p unpin    Tab unread    PgUp/Dn history    End latest    Space pause/play    q quit    Drag a room right to pin"
            }
            Mode::Browse if w >= PIN_WIDTH => {
                "/ find    ↑↓ channels    p pin channel    Tab unread    PgUp/Dn history    End latest    Space pause/play    q quit    Drag a room right to pin"
            }
            Mode::Browse if w < 90 => "/ find  ↑↓ rooms  PgUp/Dn history  Space pause  q quit",
            Mode::Browse => {
                "/ find    ↑↓ channels    Tab unread    PgUp/Dn history    End latest    Space pause/play    q quit"
            }
            Mode::Search => "↑↓ preview    Enter open channel    Esc cancel",
            Mode::Compose => "Enter send locally    Esc cancel    110 bytes maximum",
        };
        c.put(1, h - 1, w - 1, fg(MUTED), format_args!("{hint}"));
    }
    if !keep_controls || old.is_none_or(|(_, previous)| previous != app.received) {
        if keep_controls {
            c.fill(w - 21, 0, 20, 1, RAIL);
        }
        let state = if app.paused { "PAUSED" } else { "LIVE" };
        let color = if app.paused { PEACH } else { MINT };

        c.put(
            w - 21,
            0,
            20,
            emph(color),
            format_args!("{:>11}  {state}", app.received),
        );
    }
    let mut changes = app.badges.replace(super::BadgeChanges::EMPTY);
    if rail != 0 {
        let mut visible = window.first..window.first + usize::from(window.rows.height);
        if let Some((before, now)) = rail_keys.filter(|_| keep_rail) {
            // Highlight changes can affect four additional labels.
            let mut invalidate = |id: usize| {
                changes.mark(id);
                // The displayed unread count is capped at 9,999.
                app.channels[id].shown.set(u16::MAX);
            };
            if before.active != now.active {
                invalidate(before.active);
                invalidate(now.active);
            }
            if before.drag != now.drag {
                for id in [before.drag, now.drag].into_iter().flatten() {
                    invalidate(id);
                }
            }
            visible.start = visible.start.max(changes.first);
            visible.end = visible.end.min(changes.end);
        }
        for i in visible {
            let row = (i - window.first) as u16;
            let id = app.room_at(i);
            let room = &app.channels[id];
            let unread = room.unread.min(9999) as u16;
            if room.shown.replace(unread) == unread && keep_rail {
                continue;
            }
            let y = window.rows.y + row - area.y;
            if keep_rail {
                c.fill(0, y, rail, 1, RAIL);
            }
            let tone = if captured.is_some_and(|d| d.payload().id == id) {
                c.fill(0, y, rail, 1, SELECTED);
                emph(MINT)
            } else if i == window.selected {
                c.fill(0, y, rail, 1, SELECTED);
                emph(INK)
            } else if room.unread > 0 {
                fg(INK)
            } else {
                fg(MUTED)
            };
            c.put(1, y, rail - 6, tone, format_args!("# {}", room.name));
            if room.unread > 0 {
                c.put(rail - 5, y, 4, emph(MINT), format_args!("{unread:>4}"));
            }
        }
    }
    // On a split update, paint the unchanged side last. The backend
    // can then skip it while scrolling the other pane independently.
    if !restored {
        for (index, id) in [preview, pinned].into_iter().enumerate() {
            let rect = panes[index];
            if rect.is_empty() {
                continue;
            }
            if id.is_some() && keys[index] == previous[index] {
                if keep_all {
                    continue;
                }
                if frame.reuse_region(rect) {
                    if let Some(old) = &covered {
                        old.restore(frame, rect, rect.y);
                    }
                    continue;
                }
            }
            let reused = shifted.unwrap_or_else(|| {
                previous[index].zip(keys[index]).map_or(0, |(old, new)| {
                    copy_posts(
                        app,
                        frame,
                        old,
                        new,
                        covered.as_ref(),
                        keep_all.then_some(ink),
                    )
                })
            });
            let mut c = Canvas {
                buf: frame.buffer_mut(),
                scratch: &mut scratch,
                area,
            };
            transcript(
                app,
                &mut c,
                id,
                rect.x - area.x,
                rect.right() - area.x,
                index == 1,
                reused,
            );
            if index == 0 && pinned_here {
                c.put(
                    x,
                    3,
                    width,
                    fg(MUTED),
                    format_args!("Pinned · open another channel to view both"),
                );
            }
        }
    }
    if let Some(drag) = overlay {
        let rect = drag.ghost(whole, Size::new(LABEL_WIDTH as u16, 1));
        let mut cells = [Cell::EMPTY; LABEL_WIDTH];
        cells.copy_from_slice(frame.buffer_mut().row_slice(rect.y, rect.x..rect.right()));
        app.label.set(Some(Underlay { rect, cells }));
        let ready = target.contains(drag.position());
        let mut c = Canvas {
            buf: frame.buffer_mut(),
            scratch: &mut scratch,
            area,
        };
        let x = rect.x - area.x;
        let y = rect.y - area.y;
        let (color, label) = if ready {
            (MINT, "PIN")
        } else {
            (LILAC, "Drag")
        };
        c.fill(x, y, rect.width, 1, color);
        c.put(
            x + 1,
            y,
            rect.width - 1,
            emph(BACK),
            format_args!("{label} # {}", app.channels[drag.payload().id].name),
        );
    }
}

// Each channel is an append-only ring. A previous tail still present in
// the visible range identifies the entire shared prefix of the new rows.
// A switch, resize, scroll, clear or eviction falls back to a full redraw.
fn copy_posts(
    app: &Chat,
    frame: &mut Frame<'_>,
    old: PaneKey,
    new: PaneKey,
    covered: Option<&Underlay>,
    retained_width: Option<u16>,
) -> u16 {
    if old.active != new.active
        || old.scroll != 0
        || new.scroll != 0
        || old.area.position() != new.area.position()
        || old.area.height != new.area.height
    {
        return 0;
    }
    // Messages have fixed columns, no wrapping and a one-cell right
    // margin. Pinning clips the old rows. On unpin we can recover the
    // whole message only if even the longest body fit in the split view.
    let width = if old.area.width == new.area.width {
        new.area.width
    } else if old.area.width > new.area.width {
        new.area.width - RIGHT_PAD
    } else if usize::from(old.area.width)
        >= usize::from(INSET + BODY_COLUMN + RIGHT_PAD) + super::BODY_BYTES
    {
        old.area.width
    } else {
        return 0;
    };
    let Some(last) = old.last else {
        return 0;
    };
    let posts = app.history.channel(new.active);
    let count = posts.len().min(usize::from(new.area.height - 4));
    let Some(shift) = posts.iter().rev().take(count).position(|p| p.id == last) else {
        return 0;
    };
    let rows = (count - shift) as u16;
    let y = new.area.bottom() - 1 - count as u16;
    // Within a stationary pane the region after the longest post
    // already has the correct background. Include the full message ID
    // and name columns even if the body was empty.
    let copied = match retained_width {
        Some(ink) if old.area == new.area => width.min(ink),
        _ => width,
    };
    let source = Rect::new(new.area.x, y + shift as u16, copied, rows);
    if frame.copy_previous(source, Position::new(new.area.x, y)) {
        if let Some(label) = covered {
            label.restore(frame, source, y);
        }
        if width < new.area.width {
            // Only the active pane changes width on a pin or unpin.
            // Newly exposed padding also erases the old divider.
            frame.buffer_mut().fill_region(
                Rect::new(new.area.x + width, y, new.area.width - width, rows),
                Cell {
                    bg: BACK,
                    ..Cell::EMPTY
                },
            );
        }
        rows
    } else {
        0
    }
}

fn transcript(
    app: &Chat,
    c: &mut Canvas<'_>,
    preview: Option<usize>,
    rail: u16,
    w: u16,
    pinned: bool,
    reused: u16,
) {
    let h = c.area.height;
    let x = rail + INSET;
    let width = w - x - RIGHT_PAD;
    let background = if pinned { RAIL } else { BACK };
    if reused == 0 {
        c.fill(rail, 1, w - rail, h - 3, background);
    }
    if let Some(id) = preview {
        let room = &app.channels[id];
        let scroll = if !pinned && id == app.active {
            app.scroll
        } else {
            0
        };
        let rows = usize::from(h - 7);
        let posts = app.history.channel(id);
        let end = posts.len().saturating_sub(scroll);
        let start = end.saturating_sub(rows);
        let first = h - 3 - (end - start) as u16;
        if reused != 0 {
            c.fill(rail, 1, w - rail, first - 1, background);
            c.fill(
                rail,
                first + reused,
                w - rail,
                h - 2 - first - reused,
                background,
            );
        }
        if pinned {
            c.put(
                x,
                2,
                width - 15,
                emph(LILAC),
                format_args!("PINNED  # {}", room.name),
            );
        } else {
            c.put(x, 2, width - 15, emph(INK), format_args!("# {}", room.name));
        }
        if scroll == 0 {
            c.put(
                w - 15,
                2,
                14,
                fg(MUTED),
                format_args!("{:>5} recent", posts.len()),
            );
        } else {
            c.put(
                w - 15,
                2,
                14,
                emph(PEACH),
                format_args!("{scroll:>5} newer"),
            );
        }
        for (i, post) in posts
            .iter()
            .take(end)
            .skip(start + usize::from(reused))
            .enumerate()
        {
            let y = first + reused + i as u16;
            app.drawn_bytes.set(app.drawn_bytes.get().max(post.len));
            let author = usize::from(post.author);
            let name = USERS[author];
            let tint = [LILAC, MINT, PEACH, BLUE][author % 4];
            c.put(
                x,
                y,
                8,
                fg(MUTED),
                format_args!("{:>8}", post.id.get() % 100_000_000),
            );
            c.put(x + 10, y, 6, emph(tint), format_args!("{name}"));
            c.put(
                x + BODY_COLUMN,
                y,
                width - BODY_COLUMN,
                fg(INK),
                format_args!("{}", post.text()),
            );
        }
        if end == 0 {
            c.put(
                x,
                4,
                width,
                fg(MUTED),
                format_args!("No messages yet. Press Enter to write one."),
            );
        }
    } else {
        c.put(
            x,
            2,
            width,
            emph(PEACH),
            format_args!("No matching channels"),
        );
    }
}
