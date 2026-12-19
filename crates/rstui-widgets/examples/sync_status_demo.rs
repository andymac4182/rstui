//! Pending edits, delivery conflicts and local recovery actions.
use rstui_core::{Rect, Terminal, TestBackend};
use rstui_widgets::{Block, SyncAction, SyncPhase, SyncStatus};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    let panels = [
        (
            " Team inbox ",
            SyncStatus::new(SyncPhase::Waiting(8), 27)
                .attempts(2)
                .detail("Connection timed out. Edits are saved locally."),
        ),
        (
            " Project notes ",
            SyncStatus::new(SyncPhase::Conflict, 3)
                .attempts(1)
                .detail("Ada edited the same note. Compare before retrying.")
                .focus(Some(SyncAction::Retry)),
        ),
    ];
    terminal
        .draw(|frame| {
            let area = frame.area();
            for (i, (title, view)) in panels.iter().enumerate() {
                let pane = Rect::new(0, i as u16 * (area.height / 2), area.width, area.height / 2);
                let block = Block::bordered().title_str(title);
                let inner = block.inner(pane);
                frame.render_widget(block, pane);
                frame.render_widget(*view, inner);
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
