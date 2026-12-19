//! A channel directory that asks only for visible rows.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, Channel, ChannelList};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();
    let names = [
        "# announcements",
        "# billing",
        "# deployments",
        "# engineering",
        "# general",
        "# help",
        "# infrastructure",
        "# support",
    ];
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" Team   /   10,000 channels ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            let rooms = ChannelList::new(10_000, |i| {
                let n = i % names.len();
                Channel {
                    name: names[n],
                    unread: [2, 0, 0, 7, 0, 24, 0, 312][n],
                    mentioned: n == 3,
                    muted: n == 5,
                }
            })
            .offset(8_000)
            .selected(8_002);
            frame.render_widget(rooms, area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
