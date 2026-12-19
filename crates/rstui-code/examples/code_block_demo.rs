//! A review annotation on a single function. Switch themes at paint time.
use rstui_code::{CodeBlock, CodeDocument, SemanticSpan, SyntaxKind, SyntaxStyles};
use rstui_core::{Color, Modifier, Style, Terminal, TestBackend};
use rstui_widgets::{Block, TextMark, TextMarks};

fn main() {
    let source = "// Limit how many jobs can start together.\n\
fn batch(queued: usize) -> usize {\n    const LIMIT: usize = 32;\n    queued.min(LIMIT)\n}\n";
    let mut doc = CodeDocument::from_file("src/queue.rs", source);
    let name = doc.range(1).unwrap().start + 3;
    doc.apply([SemanticSpan::new(name..name + 5, SyntaxKind::Function)]);
    let marks = TextMarks::new(vec![TextMark::new(
        2,
        25..27,
        Style::new()
            .fg(Color::Yellow)
            .add_modifier(Modifier::UNDERLINED),
    )]);
    let theme = SyntaxStyles {
        keyword: Style::new().fg(Color::Magenta),
        function: Style::new().fg(Color::Cyan),
        comment: Style::new().fg(Color::Green),
        number: Style::new().fg(Color::Yellow),
        ..Default::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(52, 8)).unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Review ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(
                CodeBlock::new(&doc)
                    .file("src/queue.rs")
                    .syntax(&theme)
                    .first_number(39)
                    .focus(1..4)
                    .marks(&marks),
                area,
            );
        })
        .unwrap();
    print!("{}", terminal.backend());
}
