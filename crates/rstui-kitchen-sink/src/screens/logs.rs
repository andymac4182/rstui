//! A live log / terminal-tail experience: a stream that grows with `tick`,
//! a `grep`-style [`Input`] filter, level colouring, a [`Scrollbar`], and a
//! [`StatusBar`]. Type to filter, `↑/↓`/`PgUp`/`PgDn` scroll (pausing the
//! tail), `End` re-follows, `Home` jumps to the top.

use rstui_core::{
    Constraint, KeyCode, Layout, Line, Position, Rect, Span, Style, TextEdit, stylize::Stylize,
};
use rstui_runtime::Frame;
use rstui_widgets::{Block, BorderType, Input, Scrollbar, ScrollbarOrientation, StatusBar};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

/// The deterministic message pool the synthetic stream draws from.
const POOL: [(u8, &str); 10] = [
    (0, "GET /api/widgets 200 12ms"),
    (0, "render frame ok (cells=4096)"),
    (1, "slow paint: 34ms over budget"),
    (0, "focus moved: rail -> screen"),
    (2, "backend error: device not configured"),
    (0, "event: MouseDown(Left) @ (12,4)"),
    (1, "retrying connection (attempt 2)"),
    (0, "tick: spinner advanced"),
    (2, "panic guard: terminal restored"),
    (0, "merge-check: all gates green"),
];

const HISTORY: u64 = 600;

/// Keep matching sequence numbers in a bounded ring. A tick evaluates
/// just the new entries, even when the reader has a live filter.
#[derive(Debug)]
struct Window {
    rows: std::collections::VecDeque<u64>,
    through: u64,
    filter: String,
    lower: String,
}

fn record(i: u64) -> (u8, &'static str) {
    let n = POOL.len() as u64;
    POOL[((i % n * 7 + i / 5) % n) as usize]
}

impl Window {
    fn new() -> Self {
        Self {
            rows: std::collections::VecDeque::with_capacity(HISTORY as usize),
            through: 0,
            filter: String::new(),
            lower: String::new(),
        }
    }

    fn refresh(&mut self, tick: u64, query: &str) {
        let first = tick.saturating_sub(HISTORY);
        if self.filter != query || self.through > tick || self.through < first {
            self.rows.clear();
            self.through = first;
            if self.filter != query {
                self.filter.clear();
                self.filter.push_str(query);
                self.lower.clear();
                self.lower
                    .extend(query.chars().flat_map(char::to_lowercase));
            }
        }
        while self.rows.front().is_some_and(|&i| i < first) {
            self.rows.pop_front();
        }
        for i in self.through..tick {
            // The generated messages and sequence numbers are ASCII.
            if !self.lower.is_empty() {
                let (_, msg) = record(i);
                let text = rstui_core::format_inline!("{:>5}  {msg}", i + 1);
                if !text
                    .as_bytes()
                    .windows(self.lower.len())
                    .any(|w| w.eq_ignore_ascii_case(self.lower.as_bytes()))
                {
                    continue;
                }
            }
            self.rows.push_back(i);
        }
        self.through = tick;
    }
}

/// The log viewer's caller-owned state.
#[derive(Debug)]
pub(crate) struct State {
    query: TextEdit,
    window: std::cell::RefCell<Window>,
    /// Lines scrolled back from the tail; `0` + follow = pinned to newest.
    scroll: usize,
    follow: bool,
}

impl State {
    /// Following the tail, no filter.
    pub(crate) fn new() -> Self {
        Self {
            query: TextEdit::new(),
            window: std::cell::RefCell::new(Window::new()),
            scroll: 0,
            follow: true,
        }
    }

    /// Type to filter; arrows / pages scroll (pausing follow); `End`
    /// re-follows; `Home` jumps to the top.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        match code {
            KeyCode::Up => {
                self.follow = false;
                self.scroll += 1;
            }
            KeyCode::Down => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::PageUp => {
                self.follow = false;
                self.scroll += 10;
            }
            KeyCode::PageDown => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::End => {
                self.follow = true;
                self.scroll = 0;
            }
            KeyCode::Home => {
                self.follow = false;
                self.scroll = usize::MAX / 2;
            }
            KeyCode::Backspace => {
                self.query.delete_backward();
            }
            KeyCode::Left => {
                if self.query.value().is_empty() {
                    return ScreenOutcome::ignored();
                }
                self.query.move_left();
            }
            KeyCode::Right => {
                self.query.move_right();
            }
            KeyCode::Char(c) => self.query.insert_char(c),
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    /// Wheel scroll (pauses follow on the way up).
    pub(crate) fn on_scroll(&mut self, up: bool) {
        if up {
            self.follow = false;
            self.scroll += 3;
        } else {
            self.scroll = self.scroll.saturating_sub(3);
            if self.scroll == 0 {
                self.follow = true;
            }
        }
    }

    /// Pasted text drops into the filter box.
    pub(crate) fn on_paste(&mut self, text: &str) {
        self.query.insert_str(&text.replace('\n', " "));
    }

    /// Cut `sel` out of the filter box.
    pub(crate) fn cut(&mut self, sel: &str) -> bool {
        crate::screens::cut_field(&mut self.query, sel)
    }

    /// Draw the live tail. `tick` grows the stream.
    pub(crate) fn view(&self, theme: &Theme, tick: u64, frame: &mut Frame<'_>, area: Rect) {
        let [bar, body, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);

        // Filter bar.
        let [flabel, finput, fstate] = Layout::horizontal([
            Constraint::Length(9),
            Constraint::Fill(1),
            Constraint::Length(14),
        ])
        .areas(bar);
        frame.render_widget(Span::styled(" filter: ", theme.caption()), flabel);
        frame.render_widget(
            Input::new(&self.query)
                .focused(true)
                .placeholder("substring — e.g. error")
                .style(theme.body())
                .focus_style(Style::new().fg(theme.text).bg(theme.surface))
                .cursor_style(Style::new().fg(theme.base).bg(theme.accent))
                .placeholder_style(theme.caption()),
            finput,
        );
        let follow_tag = if self.follow {
            "● TAIL"
        } else {
            "‖ PAUSED"
        };
        Line::render_spans(
            &[follow_tag.fg(if self.follow { theme.ok } else { theme.warn })],
            fstate,
            frame.buffer_mut(),
            theme.body(),
        );

        // Log body.
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title_str(" application.log ")
            .title_style(theme.caption())
            .border_style(theme.border())
            .style(theme.body());
        let inner = block.inner(body);
        frame.render_widget(block, body);

        let mut window = self.window.borrow_mut();
        let through = if self.follow { tick } else { window.through };
        window.refresh(through, self.query.value());
        let total = through.min(HISTORY);
        let shown = window.rows.len();
        let h = inner.height as usize;
        let max_scroll = shown.saturating_sub(h);
        let scroll = if self.follow {
            0
        } else {
            self.scroll.min(max_scroll)
        };
        let end = shown.saturating_sub(scroll);
        let start = end.saturating_sub(h);

        let q = window.lower.as_str();
        for (vi, &i) in window.rows.range(start..end).enumerate() {
            let (level, msg) = record(i);
            let (tag, col) = match level {
                1 => ("WARN  ", theme.warn),
                2 => ("ERROR ", theme.err),
                _ => ("INFO  ", theme.ok),
            };
            let number = rstui_core::format_inline!("{:>5}  ", i + 1);
            let arrow = if q.is_empty() { "" } else { "   ⟵ " };
            Line::render_spans(
                &[
                    tag.fg(col).bold(),
                    number.as_str().fg(theme.text),
                    msg.fg(theme.text),
                    arrow.fg(theme.accent_alt),
                    q.fg(theme.accent_alt),
                ],
                Rect::new(
                    inner.x,
                    inner.y + vi as u16,
                    inner.width.saturating_sub(1),
                    1,
                ),
                frame.buffer_mut(),
                Style::new(),
            );
        }
        frame.render_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .content_length(shown)
                .viewport_length(h)
                .position(start)
                .style(theme.border())
                .thumb_style(Style::new().fg(theme.accent)),
            Rect::new(inner.right().saturating_sub(1), inner.y, 1, inner.height),
        );

        let count = rstui_core::format_inline!(" {shown}/{total} lines ");
        let hint = "type to filter · ↑↓ PgUp/Dn scroll · End follow";
        let mode = if self.follow { " tailing " } else { " paused " };
        StatusBar::render_spans(
            foot,
            frame.buffer_mut(),
            Style::new().fg(theme.dim).bg(theme.raised),
            [
                &[Span::styled(count.as_str(), theme.caption())],
                &[Span::styled(hint, theme.caption())],
                &[Span::styled(mode, theme.caption())],
            ],
        );
    }
}

/// A drag-select stays inside the log body (the framed stream), never the
/// filter bar or the status footer. Mirrors [`State::view`]'s split.
pub(crate) fn selection_region(pos: Position, content: Rect) -> Option<Rect> {
    let [_, body, _] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(content);
    body.contains(pos)
        .then(|| crate::screens::block_inner(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Mode;
    use rstui_core::{Terminal, TestBackend};

    #[test]
    fn wraps_filters_and_stays_put_while_paused() {
        let mut state = State::new();
        let mut terminal = Terminal::new(TestBackend::new(100, 22)).unwrap();
        let theme = Theme::new(Mode::Dark);
        let mut draw = |state: &State, tick| {
            terminal
                .draw(|frame| state.view(&theme, tick, frame, frame.area()))
                .unwrap();
            terminal.backend().to_string()
        };
        let first = draw(&state, 700);
        assert!(first.contains("  700  "));
        assert_eq!(state.window.borrow().rows.len(), 600);
        state.on_key(KeyCode::PageUp);
        let paused = draw(&state, 701);
        assert_eq!(paused, draw(&state, 9_000));
        assert!(paused.contains("PAUSED"));
        state.on_key(KeyCode::End);
        assert!(draw(&state, 9_001).contains(" 9001  "));
        state.on_paste("ErrOr");
        let filtered = draw(&state, 9_005);
        assert!(filtered.contains("backend error"));
        assert!(!filtered.contains("focus moved"));
        assert!(!state.window.borrow().rows.is_empty());
        state.on_paste(" absent");
        assert!(draw(&state, 9_006).contains("0/600 lines"));
    }
}
