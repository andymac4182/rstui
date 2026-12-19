//! Workspace sync. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, ResourcePhase, ResourceStatus};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(60, 7)).unwrap();
    use ResourcePhase::*;
    let statuses = [
        (Ready, "Channels"),
        (Loading, "Members"),
        (Refreshing, "Unread messages"),
        (Saving, "Preferences"),
        (CachedError, "Offline · 40 messages cached"),
    ];
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Workspace sync");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            for (row, (phase, label)) in (area.top()..area.bottom()).zip(statuses) {
                frame.render_widget(
                    ResourceStatus::new(phase).detail(label).retry("R retry"),
                    rstui_core::Rect::new(area.x, row, area.width, 1),
                );
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
