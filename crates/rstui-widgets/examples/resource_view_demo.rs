//! Independent panels for a cold load and a failed refresh with cached rows.
use rstui_core::{Rect, Terminal, TestBackend};
use rstui_widgets::{Block, List, ResourcePhase, ResourceView};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(58, 12)).unwrap();
    let rooms = List::plain(&[
        "# engineering       9 new",
        "# announcements     3 new",
        "# help              1 new",
    ]);
    terminal
        .draw(|frame| {
            let frame_area = frame.area();
            let h = frame_area.height / 2;
            let top = Rect::new(0, 0, frame_area.width, h);
            let bottom = Rect::new(0, h, frame_area.width, frame_area.height - h);
            let members = Block::bordered().title_str(" Members ");
            let channels = Block::bordered().title_str(" Channels ");
            let a = members.inner(top);
            let b = channels.inner(bottom);
            frame.render_widget(members, top);
            frame.render_widget(channels, bottom);
            frame.render_widget(
                ResourceView::new(ResourcePhase::Loading, "")
                    .detail("Checking team membership")
                    .tick(14),
                a,
            );
            frame.render_widget(
                ResourceView::new(ResourcePhase::CachedError, rooms)
                    .detail("Last synced 2 min ago"),
                b,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
