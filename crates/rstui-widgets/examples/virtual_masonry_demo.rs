//! Measured cards assigned to the shortest of three lanes.
use rstui_core::{Color, Style, Terminal, TestBackend, Widget};
use rstui_widgets::{Block, LaneLayout, Paragraph, VirtualMasonry};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(63, 13)).unwrap();
    let cards = [
        "Read changelog",
        "Plan release\nCheck packages\nVerify examples",
        "Merge notes\nUpdate owners",
        "Run smoke tests\nCheck snapshots\nReview timings",
        "Review copy",
        "Ship to staging",
        "Post update",
        "Notify support",
    ];
    let heights = cards.iter().map(|s| s.lines().count() + 2);
    let layout = LaneLayout::new(3, 1, heights);
    terminal
        .draw(|frame| {
            let view = VirtualMasonry::new(&layout, |item, lane, rect, buf| {
                let style = Style::new().fg([Color::Cyan, Color::Green, Color::Yellow][lane]);
                let panel = Block::bordered().style(style);
                let body = panel.inner(rect);
                panel.render(rect, buf);
                Paragraph::plain(cards[item.index])
                    .scroll_rows(item.skipped)
                    .render(body, buf);
            });
            frame.render_widget(view, frame.area());
        })
        .unwrap();
    print!("{}", terminal.backend());
}
