    // Full-width source, scrolled in both directions, with syntax and row focus.
    {
        use rstui_code::{CodeBlock, CodeDocument, SyntaxStyles};
        use rstui_core::{Color, Style};
        let line = "const TIMEOUT: u32 = 1_000; ".repeat(16) + "\n";
        let doc = CodeDocument::from_file("config.rs", line.repeat(145));
        let theme = SyntaxStyles {
            keyword: Style::new().fg(Color::Blue),
            number: Style::new().fg(Color::Cyan),
            ..Default::default()
        };
        paint!(
            CodeBlock::new(&doc)
                .file("config.rs")
                .syntax(&theme)
                .scroll(21, 27)
                .focus(35..50)
        );
    }
