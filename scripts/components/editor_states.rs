    // Unwrapped 10k-row jump and a full viewport of colored source.
    {
        use rstui_code::Editor;
        use rstui_core::{Color, Modifier, Style, TextArea};
        thread_local! {
            static TEXT: (TextArea, TextArea, Vec<Style>) = {
                let rows = ("pending ".repeat(51) + "\n").repeat(125);
                let visible = TextArea::from_value(&rows);
                let syntax = (0..rows.len())
                    .map(|i| Style::new().fg(Color::Indexed((i / 8 % 16) as u8)))
                    .collect();
                let deep = TextArea::from_value("hidden\n".repeat(10_000) + &rows);
                (visible, deep, syntax)
            };
        }
        TEXT.with(|(visible, deep, syntax)| {
            let base = Style::new().bg(Color::Blue).add_modifier(Modifier::BOLD);
            paint!(Editor::new(deep).focused(true).scroll((10_000, 4)).style(base));
            paint!(Editor::new(visible).syntax(syntax).opaque().style(base));
        });
    }
