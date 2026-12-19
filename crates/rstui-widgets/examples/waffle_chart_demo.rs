//! Request outcomes in a 100-tile grid. Symbols also distinguish the categories without color.
use rstui_core::{Color, Rect, Terminal, TestBackend};
use rstui_widgets::{Block, Slice, WaffleChart};

fn main() {
    let rows = [
        Slice::new(73, Color::Cyan, "Delivered"),
        Slice::new(18, Color::Yellow, "Queued"),
        Slice::new(9, Color::Red, "Retry"),
    ];
    let mut terminal = Terminal::new(TestBackend::new(55, 12)).unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Deliveries    last 100 jobs ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            let w = area.width.saturating_sub(21);
            frame.render_widget(
                WaffleChart::new(&rows).symbols(&['█', '▒', '░']),
                Rect::new(area.x, area.y, w, area.height),
            );
            for (i, line) in [
                "█  Delivered    73%",
                "▒  Queued       18%",
                "░  Retry         9%",
            ]
            .into_iter()
            .enumerate()
            {
                frame.render_widget(
                    line,
                    Rect::new(area.x + w + 1, area.y + 2 + 2 * i as u16, 20, 1),
                );
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
