//! Handbook · jump to a section. See the `inbox` example in `rstui` for live input.

use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, Markdown};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(48, 10)).unwrap();
    let doc=Markdown::new("# Handbook\n\nSee [deployment](#deployment).\n\n## Deployment\n\n1. Run the smoke test.\n2. Check the logs.\n\n> Esc returns to the outline.").prepare(46);
    let offset = doc.anchor("#deployment").unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str("Handbook · jump to a section");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(doc.view(offset), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
