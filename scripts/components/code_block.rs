fn code_block_updates() {
    use rstui_code::{
        CodeBlock, CodeDocument, CodeHit, CopyCode, Language, LexState, LineLexer, SemanticSpan,
        SyntaxKind, SyntaxStyles,
    };
    use rstui_core::{Color, Position, Style, Terminal, TestBackend};
    use rstui_widgets::{TextMark, TextMarks};
    let row = "let previous = 321; ".repeat(22) + "// queue\n";
    let mut doc = CodeDocument::from_file("lib.rs", row.repeat(10_000));
    let theme = SyntaxStyles {
        keyword: Style::new().fg(Color::Magenta),
        number: Style::new().fg(Color::Cyan),
        ..Default::default()
    };
    let marks = TextMarks::new(
        (0..10_000)
            .map(|row| TextMark::new(row, 25..28, Style::new().bg(Color::Blue)))
            .collect(),
    );
    let mut lexer = LineLexer::with_capacity(row.len());
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    for i in 0..32 {
        let top = 7_000 + i;
        let range = doc.range(top).unwrap();
        let start = snapshot();
        let (kinds, _) = lexer.tokens(&row, Language::Rust, LexState::default());
        assert_eq!(kinds[0], SyntaxKind::Keyword);
        doc.embedded(range.clone(), Language::Rust);
        doc.apply([SemanticSpan::new(
            range.start + 4..range.start + 12,
            SyntaxKind::Variable,
        )]);
        let view = CodeBlock::new(&doc)
            .syntax(&theme)
            .file("source.rs")
            .scroll(top, i)
            .focus(top..top + 1)
            .marks(&marks);
        terminal
            .draw(|frame| {
                let area = frame.area();
                assert_eq!(view.copy_text(area, CopyCode::Focus), row.as_str());
                let inner = view.inner(area);
                assert_eq!(
                    view.hit_test(area, Position::new(inner.x, inner.y)),
                    Some(CodeHit::Character {
                        row: top,
                        column: i,
                        offset: range.start + i
                    })
                );
                frame.render_widget(view, area);
            })
            .unwrap();
        check_allocations(start, "pan, re-lex, mark and copy a 10k-line source");
    }
}
