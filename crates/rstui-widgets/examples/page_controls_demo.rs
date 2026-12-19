//! Known totals and a cursor-backed result with another page available.
use rstui_core::{Rect, Terminal, TestBackend};
use rstui_widgets::{Block, PageAction, PageControls, PageState};
use std::num::NonZeroUsize;

fn main() {
    let size = NonZeroUsize::new(25).unwrap();
    let mut local = PageState::new(size, Some(1894));
    local.go_to(11);
    let mut remote = PageState::new(size, None);
    remote.received(None, true);
    remote.advance();
    remote.received(None, true);
    let mut terminal = Terminal::new(TestBackend::new(52, 6)).unwrap();
    terminal
        .draw(|frame| {
            for (title, y, page) in [
                (" Orders • 1,894 rows ", 0, local),
                (" Search • more results ", 3, remote),
            ] {
                let panel = Block::bordered().title_str(title);
                let outer = Rect::new(0, y, frame.area().width, 3);
                let inner = panel.inner(outer);
                frame.render_widget(panel, outer);
                frame.render_widget(
                    PageControls::new(page)
                        .sizes(&[10, 25, 50, 100])
                        .focus(Some(PageAction::Next)),
                    inner,
                );
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
