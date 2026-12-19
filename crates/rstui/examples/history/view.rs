//! Borrow only the rows intersecting the viewport. No database or worker
//! operations run in this module.
use super::{CHANNELS, History, MAX_INPUT, TARGETS};
use rstui::{core::format_inline, prelude::*};

impl History {
    fn status(&self) -> &'static str {
        if self.saving {
            "Saving…"
        } else if self.failed {
            "Save failed · Enter retries · Esc discards"
        } else if self.composing && self.draft.len() == MAX_INPUT {
            "Message full · Enter sends · Esc discards"
        } else if self.composing {
            "Write a message · Enter sends · Esc discards"
        } else if TARGETS.iter().any(|&t| self.rows.loading(t)) {
            "Loading…"
        } else if TARGETS.iter().any(|&t| self.rows.error(t).is_some()) {
            "Read failed · r reloads latest · [ ] retry page"
        } else {
            "← → channel   ↑ ↓ scroll   [ ] older/newer   r latest   Enter write   q quit"
        }
    }
    pub fn draw(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let pages = self.rows.pages();
        let title = format_inline!(
            " {}   {} rows   {} ",
            CHANNELS[self.channel],
            pages.len(),
            self.status()
        );
        let fg = Color::Rgb(221, 231, 244);
        let accent = Color::Rgb(111, 231, 197);
        let dim = Color::Rgb(137, 163, 196);
        let base = Style::new().fg(fg).bg(Color::Rgb(16, 23, 36));
        let panel = Block::bordered()
            .title_str(&title)
            .style(base)
            .title_style(Style::new().fg(accent).add_modifier(Modifier::BOLD))
            .border_style(Style::new().fg(dim));
        let mut body = panel.inner(area);
        frame.render_widget(panel, area);
        if body.is_empty() {
            return;
        }
        if self.composing {
            body.height -= 1;
            let field = Rect::new(body.x, body.bottom(), body.width, 1);
            frame.render_widget(
                Input::new(&self.draft)
                    .focused(!self.saving)
                    .placeholder("Message")
                    .style(base),
                field,
            );
        }
        if body.is_empty() {
            return;
        }
        let axis = VirtualAxis::uniform(pages.len(), 1);
        let top = self.selected.saturating_sub(usize::from(body.height) / 2);
        let list = VirtualList::new(&axis, |row, rect, buf| {
            let Some(post) = pages.get(row.index) else {
                return;
            };
            let current = row.index == self.selected;
            let style = if current {
                base.bg(Color::Rgb(41, 64, 94))
            } else {
                base
            };
            if current {
                buf.set_style(rect, style);
            }
            let seq = format_inline!(
                " {} {:>8}   ",
                if current { "›" } else { " " },
                post.sequence
            );
            Paragraph::render_runs(
                [
                    (seq.as_str(), style.fg(dim)),
                    (
                        post.value.author.as_str(),
                        style.fg(accent).add_modifier(Modifier::BOLD),
                    ),
                    ("   ", style),
                    (post.value.body.as_str(), style),
                ]
                .into_iter(),
                Alignment::Left,
                None,
                rect,
                buf,
            );
        })
        .offset(top);
        frame.render_widget(list, body);
    }
}
