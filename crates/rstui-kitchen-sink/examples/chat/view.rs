//! Project only the visible channel and history windows into the frame.

use super::{Chat, Mode, PaneKey, RATE, USERS};
use rstui_core::{Buffer, Cell, Color, Modifier, Position, Rect, Style};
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
    let (w, h) = (area.width, area.height);
    if area.is_empty() {
        return;
    }
    let mut scratch = app.scratch.borrow_mut();
    let mut c = Canvas {
        buf: frame.buffer_mut(),
        scratch: &mut scratch,
        area,
    };
    if w < 42 || h < 9 {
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
    let rail = if w >= 72 { 24 } else { 0 };
    let searching = app.mode == Mode::Search;
    let preview = if searching {
        app.matches.get(app.selected).copied()
    } else {
        Some(app.active)
    };
    let count = if searching {
        app.matches.len()
    } else {
        app.channels.len()
    };
    let cursor = if searching { app.selected } else { app.active };
    let state = if app.paused { "PAUSED" } else { "LIVE" };
    let color = if app.paused { PEACH } else { MINT };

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
    c.put(
        w - 21,
        0,
        20,
        emph(color),
        format_args!("{:>11}  {state}", app.received),
    );

    if rail != 0 {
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
        let height = usize::from(h - 5);
        let start = cursor
            .saturating_sub(height / 2)
            .min(count.saturating_sub(height));
        for (row, i) in (start..count).take(height).enumerate() {
            let id = if searching { app.matches[i] } else { i };
            let room = &app.channels[id];
            let y = 4 + row as u16;
            let tone = if i == cursor {
                c.fill(0, y, rail, 1, SELECTED);
                emph(INK)
            } else if room.unread > 0 {
                fg(INK)
            } else {
                fg(MUTED)
            };
            c.put(1, y, rail - 6, tone, format_args!("# {}", room.name));
            if room.unread > 0 {
                c.put(
                    rail - 5,
                    y,
                    4,
                    emph(MINT),
                    format_args!("{:>4}", room.unread.min(9999)),
                );
            }
        }
    }

    let x = rail + 2;
    let width = w - x - 1;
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
    let pinned = app.pinned.filter(|id| w >= 180 && Some(*id) != preview);
    let hint = match app.mode {
        Mode::Browse if w >= 180 && app.pinned.is_some() => {
            "/ find    ↑↓ channels    p unpin    Tab unread    PgUp/Dn history    End latest    Space pause/play    q quit"
        }
        Mode::Browse if w >= 180 => {
            "/ find    ↑↓ channels    p pin channel    Tab unread    PgUp/Dn history    End latest    Space pause/play    q quit"
        }
        Mode::Browse if w < 90 => "/ find  ↑↓ rooms  PgUp/Dn history  Space pause  q quit",
        Mode::Browse => {
            "/ find    ↑↓ channels    Tab unread    PgUp/Dn history    End latest    Space pause/play    q quit"
        }
        Mode::Search => "↑↓ preview    Enter open channel    Esc cancel",
        Mode::Compose => "Enter send locally    Esc cancel    110 bytes maximum",
    };
    c.put(1, h - 1, w - 1, fg(MUTED), format_args!("{hint}"));

    let divider = if pinned.is_some() {
        rail + (w - rail) / 2
    } else {
        w
    };
    let whole = Rect::new(area.x + rail, area.y + 1, w - rail, h - 3);
    let panes = [
        Rect::new(whole.x, whole.y, divider - rail, whole.height),
        Rect::new(area.x + divider, whole.y, w - divider, whole.height),
    ];
    let hint = w >= 180 && app.pinned.is_some() && pinned.is_none();
    let keys = [0, 1].map(|index| {
        [preview, pinned][index].map(|id| PaneKey {
            active: id,
            last: app.channels[id].posts.back().map(|p| p.id),
            scroll: if index == 0 && id == app.active {
                app.scroll
            } else {
                0
            },
            area: panes[index],
            hint: index == 0 && hint,
        })
    });
    let previous = app.pane.replace(Some(keys)).unwrap_or([None; 2]);
    if preview.is_some() && previous == keys && frame.reuse_region(whole) {
        return;
    }
    for (index, id) in [preview, pinned].into_iter().enumerate() {
        let rect = panes[index];
        if rect.is_empty() {
            continue;
        }
        if id.is_some() && keys[index] == previous[index] && frame.reuse_region(rect) {
            continue;
        }
        let reused = previous[index]
            .zip(keys[index])
            .map_or(0, |(old, new)| copy_posts(app, frame, old, new));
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
        if index == 0 && hint {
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

// Each channel is an append-only ring. A previous tail still present in
// the visible range identifies the entire shared prefix of the new rows.
// A switch, resize, scroll, clear or eviction falls back to a full redraw.
fn copy_posts(app: &Chat, frame: &mut Frame<'_>, old: PaneKey, new: PaneKey) -> u16 {
    if old.active != new.active || old.scroll != 0 || new.scroll != 0 || old.area != new.area {
        return 0;
    }
    let Some(last) = old.last else {
        return 0;
    };
    let room = &app.channels[new.active];
    let count = room.posts.len().min(usize::from(new.area.height - 4));
    let Some(shift) = room
        .posts
        .iter()
        .rev()
        .take(count)
        .position(|p| p.id == last)
    else {
        return 0;
    };
    let rows = (count - shift) as u16;
    let y = new.area.bottom() - 1 - count as u16;
    let source = Rect::new(new.area.x, y + shift as u16, new.area.width, rows);
    if frame.copy_previous(source, Position::new(new.area.x, y)) {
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
    let x = rail + 2;
    let width = w - x - 1;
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
        let end = room.posts.len().saturating_sub(scroll);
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
                format_args!("{:>5} recent", room.posts.len()),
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
        for (i, post) in room
            .posts
            .range(start + usize::from(reused)..end)
            .enumerate()
        {
            let y = first + reused + i as u16;
            let author = usize::from(post.author);
            let name = USERS[author];
            let tint = [LILAC, MINT, PEACH, BLUE][author % 4];
            c.put(
                x,
                y,
                8,
                fg(MUTED),
                format_args!("{:>8}", post.id % 100_000_000),
            );
            c.put(x + 10, y, 6, emph(tint), format_args!("{name}"));
            c.put(
                x + 17,
                y,
                width - 17,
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
