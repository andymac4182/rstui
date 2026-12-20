//! Inspect an overnight interval spanning leap day, without a clock dependency.
use rstui_core::{Color, Modifier, Rect, Style, Terminal, TestBackend};
use rstui_widgets::{Block, CalendarMonth, DateRangeField, DateRangePicker, DateRangeState};

fn main() {
    // The application maps 1 February to day 1 on its calendar axis.
    let months = [
        CalendarMonth::new(2028, 2, 29, 2, 1),
        CalendarMonth::new(2028, 3, 31, 3, 30),
    ];
    let mut range = DateRangeState::new(months, 27..=30).unwrap();
    assert!(range.set_times(21 * 60, 9 * 60, 15));
    range.open(DateRangeField::Start);
    let mut terminal = Terminal::new(TestBackend::new(60, 15)).unwrap();
    terminal
        .draw(|frame| {
            let bounds = frame.area();
            let edge = Style::new().fg(Color::Cyan);
            let active = edge.add_modifier(Modifier::BOLD | Modifier::REVERSED);
            frame.render_widget(
                Block::bordered()
                    .border_style(edge)
                    .title_str(" Activity history ")
                    .bottom_title_str(" Tab  Next    Enter  Confirm    Esc  Undo "),
                bounds,
            );
            let body = Rect::new(
                bounds.x + 4,
                bounds.y + 2,
                bounds.width.saturating_sub(8),
                1,
            );
            let buf = frame.buffer_mut();
            let caption = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
            buf.set_str((32, 5).into(), "Query window", caption);
            buf.set_str((32, 7).into(), "27 Feb 2028   21:00", Style::new());
            buf.set_str((32, 8).into(), "01 Mar 2028   09:00", Style::new());
            buf.set_str((32, 10).into(), "Includes leap day", edge);
            frame.render_widget(
                DateRangePicker::new(&range)
                    .first_weekday(1)
                    .focus_style(active)
                    .range_style(edge.add_modifier(Modifier::UNDERLINED))
                    .selected_style(active),
                body,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
