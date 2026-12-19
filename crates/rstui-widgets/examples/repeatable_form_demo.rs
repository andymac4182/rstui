//! Configure repeatable delivery targets. Page Up and Page Down move
//! between editors while Tab stays within the selected row.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, FieldKind, FieldSpec, FormArray, RepeatableForm};

fn main() {
    let labels = [
        "Build queue",
        "Documentation",
        "Mobile",
        "Operations",
        "Releases",
        "Support",
    ];
    let mut rows = FormArray::from_rows(labels.into_iter().enumerate().map(|(i, label)| {
        (
            100 + i as u64,
            label,
            [
                FieldSpec::new(1, "Channel", FieldKind::Text)
                    .required()
                    .initial("#releases")
                    .hint("Name starts with #"),
                FieldSpec::new(
                    2,
                    "Notify",
                    FieldKind::choices(["All activity", "Mentions", "None"]),
                )
                .initial("Mentions"),
                FieldSpec::new(3, "Active", FieldKind::Toggle).initial("true"),
                FieldSpec::new(4, "Keep days", FieldKind::Integer { min: 1, max: 365 })
                    .initial("30")
                    .when_toggle(3, true)
                    .hint("Choose 1 to 365 days"),
            ],
        )
    }))
    .unwrap();
    rows.focus(104, Some(2));
    let mut terminal = Terminal::new(TestBackend::new(76, 10)).unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered()
                .title_str(" Delivery targets ")
                .bottom_title_str(" Page Up / Down   Switch     Tab   Next field ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(RepeatableForm::new(&rows).sidebar(21).label_width(14), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
