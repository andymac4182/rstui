//! Switch between two ways to run a local project.
use rstui_core::{Color, Modifier, Style, Terminal, TestBackend};
use rstui_widgets::{Block, ExampleMode, Markdown};

fn main() {
    let source = "## Source\n\nRun from a checkout.\n\n## Project\n\n> [!TIP]\n> Start from a saved settings wizard.\n\n- [x] Create the project\n- [ ] Run the example\n\n```sh\ncargo xtask new ../prefs settings\n```\n\n## Release\n\nUse a release build.";
    let examples = Markdown::new(source).prepare_examples(48, ExampleMode::Sections);
    let mut terminal = Terminal::new(TestBackend::new(50, 12)).unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Quick start ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(
                examples.view(1).highlight_style(
                    Style::new()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ),
                area,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
