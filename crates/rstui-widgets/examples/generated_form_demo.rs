//! Build a settings panel from ordinary field definitions.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, FieldKind, FieldSpec, FormModel, GeneratedForm};

fn main() {
    let mut model = FormModel::new([
        FieldSpec::new(1, "Channel", FieldKind::Text)
            .initial("release-notes")
            .required()
            .hint("The room name shown in the sidebar"),
        FieldSpec::new(
            2,
            "Visibility",
            FieldKind::choices(["Team", "Public", "Private"]),
        )
        .initial("Team")
        .hint("Use the arrow keys"),
        FieldSpec::new(3, "History", FieldKind::Integer { min: 1, max: 365 })
            .initial("30")
            .required()
            .hint("Retain messages for 1 to 365 days"),
        FieldSpec::new(4, "Watch", FieldKind::Toggle)
            .initial("true")
            .hint("Receive mentions in your inbox"),
    ])
    .unwrap();
    model.focus(2);
    let mut terminal = Terminal::new(TestBackend::new(64, 10)).unwrap();
    terminal
        .draw(|frame| {
            let panel = Block::bordered().title_str(" Channel settings ");
            let area = panel.inner(frame.area());
            frame.render_widget(panel, frame.area());
            frame.render_widget(GeneratedForm::new(&model).label_width(16), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
