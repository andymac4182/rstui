//! Pan and highlight clickable nodes while keeping the frame fixed.
use rstui_core::{Color, Modifier, Style, Terminal, TestBackend};
use rstui_widgets::{Block, Mermaid};

fn main() {
    let graph = r#"graph LR
        A[Collect] --> B[Compile]
        B --> C[Unit tests]
        B --> D[Integration]
        C --> E[Publish]
        D --> E
        click C "tests"
        click D "integration"
    "#;
    let mut terminal = Terminal::new(TestBackend::new(72, 15)).unwrap();
    let image = Mermaid::new(graph)
        .block(
            Block::bordered()
                .title_str(" Pipeline ")
                .bottom_title_str(" Selected · Integration "),
        )
        .prepare(terminal.area().size());
    terminal
        .draw(|frame| {
            let area = frame.area();
            let view = image
                .view()
                .highlight_link(1, Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));
            let offset = view.reveal_link(1, area).unwrap_or_default();
            frame.render_widget(view.offset(offset), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
