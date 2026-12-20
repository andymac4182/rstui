//! A Kanban-board experience: four columns of cards. `↑/↓` pick a card,
//! `←/→` move the selected card to the previous / next column (carrying the
//! selection), `Enter` opens it. Column headers carry a count [`Badge`].
//!
//! **Mouse**: press a card and drag it into another column to move it — the
//! dragged card follows the pointer as a ghost and the column under it
//! highlights as the drop target; releasing over a different column moves
//! the card there (a release that did not cross a column is just a select).
//! The shell routes the press/drag/release here via the
//! [`on_press`](State::on_press) / [`on_pointer_drag`](State::on_pointer_drag)
//! / [`on_release`](State::on_release) seam (the same `Cell`/geometry mouse
//! discipline the rest of the kitchen sink uses).

use rstui_core::{Constraint, KeyCode, Layout, Margin, Modifier, Position, Rect, Size, Style};
use rstui_runtime::Frame;
use rstui_widgets::{Badge, BadgeLevel, Block, BorderType, Borders, Drag, Paragraph, Wrap};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

const COLUMNS: [&str; 4] = ["Backlog", "In Progress", "Review", "Done"];

const MOVED: [&str; 4] = [
    "Moved to Backlog",
    "Moved to In Progress",
    "Moved to Review",
    "Moved to Done",
];

/// The source slot stays unchanged while the pointer moves.
#[derive(Debug, Clone, Copy)]
struct Card {
    from_col: usize,
    from_row: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Column {
    revision: u64,
    count: usize,
}

pub(crate) type CardLayout = [Column; COLUMNS.len()];

/// The board's caller-owned state: a card list per column, the cursor, and
/// the optional in-flight drag (all plain model state the pure `view` reads).
#[derive(Debug)]
pub(crate) struct State {
    cards: [Vec<&'static str>; COLUMNS.len()],
    revisions: [u64; COLUMNS.len()],
    col: usize,
    row: usize,
    drag: Option<Drag<Card>>,
}

impl State {
    /// A seeded board.
    pub(crate) fn new() -> Self {
        let seed: [&[&str]; 4] = [
            &[
                "Audit widget catalog",
                "Design 10 experiences",
                "Theme: light mode",
            ],
            &["Chat composer", "Grouped nav rail"],
            &["Merge-back protocol"],
            &["Kitchen-sink crate", "Harness tests"],
        ];
        // Any column can receive every card, including on its first drop.
        let count = seed.iter().map(|column| column.len()).sum();
        let cards = seed.map(|items| {
            let mut column = Vec::with_capacity(count);
            column.extend_from_slice(items);
            column
        });
        Self {
            cards,
            revisions: [0; COLUMNS.len()],
            col: 0,
            row: 0,
            drag: None,
        }
    }

    pub(crate) fn card_layout(&self) -> CardLayout {
        std::array::from_fn(|ci| Column {
            revision: self.revisions[ci],
            count: self.cards[ci].len(),
        })
    }

    fn move_card(&mut self, from: usize, index: usize, dst: usize) -> ScreenOutcome {
        let card = self.cards[from].remove(index);
        self.cards[dst].push(card);
        for ci in [from, dst] {
            self.revisions[ci] = self.revisions[ci].wrapping_add(1);
        }
        self.col = dst;
        self.row = self.cards[dst].len() - 1;
        ScreenOutcome::with_toast(crate::screens::ToastLevel::Info, MOVED[dst])
    }

    fn clamp(&mut self) {
        self.col = self.col.min(COLUMNS.len() - 1);
        let n = self.cards[self.col].len();
        self.row = if n == 0 { 0 } else { self.row.min(n - 1) };
    }

    /// The four column rects for a `content` area — the single source both
    /// `view` and the mouse hit-tests derive geometry from, so they can
    /// never disagree.
    fn columns(content: Rect) -> [Rect; 4] {
        Layout::horizontal([Constraint::Fill(1); 4]).areas(content)
    }

    /// The `(column, card)` under `pos`, if any. Cards start 3 rows down
    /// (border + count) at 3 rows each — the inverse of `view`'s layout.
    fn card_at(&self, pos: Position, content: Rect) -> Option<(usize, usize)> {
        for (ci, c) in Self::columns(content).into_iter().enumerate() {
            let inner = c.inner(Margin::new(1, 1));
            if inner.contains(pos) {
                let idx = (pos.y - inner.y).checked_sub(2)? / 3;
                // Only complete cards are drawn. The count, frame and
                // clipped tail must never pick up an invisible card.
                let fits = idx < inner.height.saturating_sub(2) / 3;
                return (fits && usize::from(idx) < self.cards[ci].len())
                    .then_some((ci, usize::from(idx)));
            }
        }
        None
    }

    /// The column whose rect contains `pos` (the drop target).
    fn col_at(&self, pos: Position, content: Rect) -> Option<usize> {
        Self::columns(content).iter().position(|c| c.contains(pos))
    }

    /// `↑/↓` pick a card, `←/→` move it across columns, `Enter` opens it.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        match code {
            KeyCode::Up => self.row = self.row.saturating_sub(1),
            KeyCode::Down => {
                let n = self.cards[self.col].len();
                if n > 0 {
                    self.row = (self.row + 1).min(n - 1);
                }
            }
            KeyCode::Left | KeyCode::Right => {
                let dst = if code == KeyCode::Left {
                    if self.col == 0 {
                        return ScreenOutcome::ignored();
                    }
                    self.col - 1
                } else {
                    (self.col + 1).min(COLUMNS.len() - 1)
                };
                if dst != self.col && !self.cards[self.col].is_empty() {
                    return self.move_card(self.col, self.row, dst);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                if let Some(c) = self.cards[self.col].get(self.row) {
                    return ScreenOutcome::with_toast(
                        crate::screens::ToastLevel::Info,
                        format!("Open: {c}"),
                    );
                }
            }
            _ => return ScreenOutcome::ignored(),
        }
        self.clamp();
        ScreenOutcome::consumed()
    }

    /// Click a card to select it (the non-drag click path the shell routes
    /// when a press did not land on a card).
    pub(crate) fn on_click(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        if let Some((ci, idx)) = self.card_at(pos, content) {
            self.col = ci;
            self.row = idx;
            return ScreenOutcome::consumed();
        }
        ScreenOutcome::ignored()
    }

    /// Drop pointer capture without applying a move or a click.
    pub(crate) fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// Pointer pressed: if it landed on a card, select it and pick it up
    /// (return *consumed* so the shell routes the rest of the gesture here).
    /// Otherwise ignore it so the shell treats it as a plain click.
    pub(crate) fn on_press(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        if let Some((ci, idx)) = self.card_at(pos, content) {
            self.col = ci;
            self.row = idx;
            self.drag = Some(
                Drag::new(
                    Card {
                        from_col: ci,
                        from_row: idx,
                    },
                    pos,
                )
                .threshold(0),
            );
            return ScreenOutcome::consumed();
        }
        self.drag = None;
        ScreenOutcome::ignored()
    }

    /// Pointer moved while carrying a card — track it for the ghost +
    /// drop-target highlight.
    pub(crate) fn on_pointer_drag(&mut self, pos: Position, _content: Rect) -> ScreenOutcome {
        if let Some(d) = &mut self.drag {
            d.move_to(pos);
            return ScreenOutcome::consumed();
        }
        ScreenOutcome::ignored()
    }

    /// Pointer released: drop the carried card into the column under it. A
    /// release that did not cross into another column is just the select
    /// the press already made.
    pub(crate) fn on_release(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let Some(drag) = self.drag.take() else {
            return ScreenOutcome::ignored();
        };
        let d = drag.payload();
        if let Some(dst) = self.col_at(pos, content) {
            if dst != d.from_col && d.from_row < self.cards[d.from_col].len() {
                return self.move_card(d.from_col, d.from_row, dst);
            }
        }
        self.clamp();
        ScreenOutcome::consumed()
    }

    /// The four inactive frames never change while a card is in flight.
    pub(crate) fn view(&self, theme: &Theme, _tick: u64, frame: &mut Frame<'_>, area: Rect) {
        for (ci, rect) in Self::columns(area).into_iter().enumerate() {
            frame.render_widget(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title_padded(COLUMNS[ci])
                    .title_style(theme.caption())
                    .border_style(theme.border()),
                rect,
            );
        }
        self.draw_cards(theme, frame, area, None);
    }

    /// Repaint changed columns once, even across a batch of moves.
    pub(crate) fn draw_cards(
        &self,
        theme: &Theme,
        frame: &mut Frame<'_>,
        area: Rect,
        old: Option<&CardLayout>,
    ) {
        let levels = [
            BadgeLevel::Neutral,
            BadgeLevel::Info,
            BadgeLevel::Warning,
            BadgeLevel::Success,
        ];
        for (ci, rect) in Self::columns(area).into_iter().enumerate() {
            let inner = rect.inner(Margin::new(1, 1));
            if inner.is_empty() {
                continue;
            }
            if let Some(columns) = old {
                let previous = columns[ci];
                if previous.revision == self.revisions[ci] {
                    continue;
                }
                // A shortened column must also erase its old tail. Do
                // not touch the enclosing column border or lower rows.
                let rows = self.cards[ci].len().max(previous.count);
                let mut blank = rstui_core::Cell::EMPTY;
                blank.apply_style(theme.body());
                let height = inner.height.min(2 + rows as u16 * 3);
                frame
                    .buffer_mut()
                    .fill_region(Rect { height, ..inner }, blank);
            }
            frame.render_widget(
                Badge::plain(&rstui_core::format_inline!(
                    "{} cards",
                    self.cards[ci].len()
                ))
                .level(levels[ci]),
                Rect::new(inner.x, inner.y, inner.width, 1),
            );

            for (ri, card) in self.cards[ci].iter().enumerate() {
                // A card has a title row and two border rows. Keep the
                // stride and visibility test in sync with `card_at`.
                let offset = 2 + ri as u16 * 3;
                if offset + 3 > inner.height {
                    break;
                }
                let y = inner.y + offset;
                let rect = Rect::new(inner.x, y, inner.width, 3);
                Self::draw_card(theme, frame, rect, card, false, false);
            }
        }
    }

    fn draw_card(
        theme: &Theme,
        frame: &mut Frame<'_>,
        crect: Rect,
        card: &str,
        here: bool,
        lifted: bool,
    ) {
        let cblock = Block::bordered()
            .border_type(if here {
                BorderType::Thick
            } else {
                BorderType::Plain
            })
            .border_style(if here {
                theme.border_focused()
            } else {
                theme.border()
            });
        let ci_in = cblock.inner(crect);
        frame.render_widget(cblock, crect);
        let style = if lifted {
            theme.body().fg(theme.dim)
        } else if here {
            theme.accent_text()
        } else {
            theme.body()
        };
        let buf = frame.buffer_mut();
        Paragraph::render_plain(card, style, Some(Wrap { trim: true }), ci_in, buf);
    }

    /// Selection, drop target and ghost stay above the cached cards.
    pub(crate) fn view_cards(
        &self,
        theme: &Theme,
        frame: &mut Frame<'_>,
        area: Rect,
        preview: bool,
    ) {
        let drag = self.drag.filter(|_| preview);
        for (ci, rect) in Self::columns(area).into_iter().enumerate() {
            let target =
                drag.is_some_and(|d| ci != d.payload().from_col && rect.contains(d.position()));
            if !rect.is_empty() && (ci == self.col || target) {
                // Keep the target unmistakable without sending a pair of
                // cursor jumps per terminal row when a column changes.
                frame.render_widget(
                    Block::new()
                        .borders(Borders::TOP | Borders::LEFT | Borders::RIGHT)
                        .border_type(BorderType::Rounded)
                        .title_parts(&[" ", COLUMNS[ci], if target { " ⤵ " } else { " " }])
                        .title_style(if target {
                            theme.selection()
                        } else {
                            theme.accent_text()
                        })
                        .border_style(theme.border_focused()),
                    Rect { height: 1, ..rect },
                );
            }
            if ci == self.col {
                let inner = rect.inner(Margin::new(1, 1));
                let offset = 2 + self.row as u16 * 3;
                if inner.width != 0 && offset + 3 <= inner.height {
                    if let Some(card) = self.cards[ci].get(self.row) {
                        let slot = Rect::new(inner.x, inner.y + offset, inner.width, 3);
                        let mut blank = rstui_core::Cell::EMPTY;
                        blank.apply_style(theme.body());
                        frame.buffer_mut().fill_region(slot, blank);
                        Self::draw_card(theme, frame, slot, card, true, drag.is_some());
                    }
                }
            }
        }

        if let Some(drag) = drag {
            let d = drag.payload();
            if let Some(card) = self.cards.get(d.from_col).and_then(|c| c.get(d.from_row)) {
                let w = (card.chars().count() as u16 + 4).min(24);
                let grect = drag.ghost(area, Size::new(w, 3));
                let gblock = Block::bordered()
                    .border_type(BorderType::Thick)
                    .border_style(theme.border_focused())
                    .style(Style::new().bg(theme.raised));
                let gin = gblock.inner(grect);
                let buf = frame.buffer_mut();
                gblock.render_opaque(grect, buf);
                Paragraph::render_plain(
                    card,
                    Style::new()
                        .fg(theme.accent)
                        .bg(theme.raised)
                        .add_modifier(Modifier::BOLD),
                    Some(Wrap { trim: true }),
                    gin,
                    buf,
                );
            }
        }
    }
}
