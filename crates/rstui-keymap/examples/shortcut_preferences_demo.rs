//! A shortcut preferences screen with an in-progress alternative binding.
use rstui_core::{KeyEvent, Terminal, TestBackend};
use rstui_keymap::{Action, Keymap, Keymaps, ShortcutPreferences};

fn main() {
    let mut maps = Keymaps::from_maps(vec![
        Keymap::new("Workspace")
            .bound(Action::Custom("files.open"), &["ctrl+o"])
            .bound(Action::Custom("files.save"), &["ctrl+s"])
            .bound(Action::Custom("files.close"), &["ctrl+w"])
            .bound(Action::Palette, &["ctrl+p"])
            .bound(Action::Help, &["?"])
            .bound(Action::Quit, &["ctrl+q"]),
    ]);
    maps.set_override(Action::Custom("files.open"), "ctrl+o, g f");
    let mut panel = ShortcutPreferences::new(&maps);
    panel.select(1);
    panel.record(true);
    let mut terminal = Terminal::new(TestBackend::new(62, 9)).unwrap();
    panel.handle(KeyEvent::char('g'), &mut maps, terminal.area());
    panel.handle(KeyEvent::char('s'), &mut maps, terminal.area());
    terminal
        .draw(|frame| frame.render_widget(&panel, frame.area()))
        .unwrap();
    print!("{}", terminal.backend());
}
