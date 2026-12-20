//! The scroll offsets are a function of the selected cell and actual frame size.
use super::Traffic;
use rstui::{core::format_inline, prelude::*, widgets::TableStyle};

impl Traffic {
    pub(super) fn draw(&self, frame: &mut Frame<'_>) {
        let bounds = frame.area();
        let previous_left = self.viewport.get().1;
        self.viewport.set((Rect::default(), 0));
        if bounds.is_empty() {
            return;
        }
        let fg = Color::Rgb(217, 228, 240);
        let mint = Color::Rgb(110, 230, 197);
        let base = Style::new().fg(fg).bg(Color::Rgb(15, 24, 37));
        let bar = Style::new().fg(mint).bg(Color::Rgb(30, 49, 67));
        let selected = Color::Rgb(41, 69, 88);
        let current = self.display.active().map_or(0, |(i, _)| i);
        let top = format_inline!(
            "  CHANNEL ACTIVITY    10,000 channels    Row {} / {}    {}",
            current + 1,
            self.display.len(),
            if self.resize.is_some() {
                "Resizing…    Esc cancel"
            } else if self.saved.saving() {
                "Saving…"
            } else if self.saved.dirty() {
                "Unsaved layout"
            } else {
                "Saved layout"
            }
        );
        let actions = if self.failed {
            "  Could not save layout    q retry    Esc discard and quit"
        } else {
            "  q save & quit    Enter fold    Arrows move    s sort    drag │ or - + width    [ ] move    p pin    h hide    r reset"
        };
        let stripe = |frame: &mut Frame<'_>, y, text: &str| {
            Paragraph::render_runs(
                std::iter::once((text, bar)),
                Alignment::Left,
                None,
                Rect::new(bounds.x, y, bounds.width, 1),
                frame.buffer_mut(),
            );
        };
        frame.buffer_mut().set_style(bounds, base);
        stripe(frame, bounds.y, &top);
        if bounds.height < 2 {
            return;
        }
        stripe(frame, bounds.bottom() - 1, actions);
        let area = Rect::new(bounds.x, bounds.y + 1, bounds.width, bounds.height - 2);
        if area.is_empty() {
            return;
        }
        let rows = self.groups.view(&self.source);
        let table = VirtualTable::new(&rows, &self.display)
            .sort_indicators(&self.sort)
            .resize_handles(bar)
            .style(TableStyle {
                body: base,
                header: bar.add_modifier(Modifier::BOLD),
                range: Style::new().bg(selected),
                active: Style::new()
                    .bg(mint)
                    .fg(Color::Rgb(13, 35, 41))
                    .add_modifier(Modifier::BOLD),
                ..TableStyle::default()
            });
        let top = current.saturating_sub(usize::from(area.height) / 2);
        // Preserve the viewport while a pointer owns the divider.
        let left = if self.resize.is_some() {
            previous_left
        } else {
            table.reveal(area).unwrap_or_default().1
        };
        self.viewport.set((area, left));
        frame.render_widget(table.offsets(top, left), area);
    }
}
