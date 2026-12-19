//! Keep the active section visible as the document scrolls.
use rstui_core::{Color, Modifier, Style, Terminal, TestBackend};
use rstui_widgets::{Block, DocumentOutline, Markdown};

fn main() {
    let doc=Markdown::new("# Getting started\n## Install\n## First run\n# Message history\n## Retention\n### Pinning\n## Offline edits\n# Shortcuts").prepare(70);
    let row = doc.anchor("retention").unwrap();
    let mut terminal = Terminal::new(TestBackend::new(38, 10)).unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" On this page ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(
                DocumentOutline::new(&doc).follow(row).styles(
                    Style::new(),
                    Style::new()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                area,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
