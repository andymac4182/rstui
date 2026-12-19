//! Preview a conflict, then edit the proposed shortcut before saving.

use rstui_core::{KeyCode, KeyEvent, Rect, Terminal, TestBackend};
use rstui_keymap::{Action, Keymap, Keymaps, ShortcutRecorder};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(62, 6)).unwrap();
    let mut keys = Keymaps::from_maps(vec![Keymap::new("Review").bound(Action::Quit, &["q"])]);
    let mut draft = ShortcutRecorder::new(Action::Help);
    draft.handle(KeyEvent::from_code(KeyCode::Char('q')), &mut keys);
    let mut revised = draft.clone();
    for code in [KeyCode::Backspace, KeyCode::Char('g'), KeyCode::Char('h')] {
        revised.handle(KeyEvent::from_code(code), &mut keys);
    }
    terminal
        .draw(|frame| {
            frame.render_widget(&draft, Rect::new(0, 0, 62, 2));
            frame.render_widget(&revised, Rect::new(0, 3, 62, 2));
        })
        .unwrap();
    print!("{}", terminal.backend());
}
