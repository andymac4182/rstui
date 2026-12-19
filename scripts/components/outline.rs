fn outline_updates() {
    use rstui_core::{Buffer, Color, Position, Rect, Style, Widget};
    use rstui_widgets::{DocumentCursor, DocumentOutline, Markdown, TextMark, TextMarks};
    let src = "# Reader\n\nSee [index](#reader).\n\n".repeat(10000);
    let document = Markdown::new(&src).prepare(340);
    let marks = TextMarks::new(
        (0..document.line_count())
            .step_by(4)
            .map(|row| TextMark::line(row, Style::new().fg(Color::Red)))
            .collect(),
    );
    let mut buffer = Buffer::empty(Rect::new(0, 0, 400, 120));
    let outline = Rect::new(0, 0, 60, 120);
    let article = Rect::new(60, 0, 340, 120);
    let mut cursor = DocumentCursor::new(16);
    let start = snapshot();
    for n in (1..10_000).step_by(97) {
        let h = &document.headings()[n];
        assert!(cursor.jump(&document, h.row));
        let row = cursor.row(&document);
        let view = DocumentOutline::new(&document).follow(row);
        view.render(outline, &mut buffer);
        let y = (n - view.first(120)) as u16;
        assert_eq!(view.hit_test(outline, Position::new(0, y)), Some(n));
        document
            .view(row)
            .marks(&marks)
            .render(article, &mut buffer);
        assert!(cursor.follow(&document, "#reader"));
        assert!(cursor.back());
        assert!(cursor.forward());
    }
    check_allocations(
        start,
        "10,000 document headings, jump history, annotations and scrolling",
    );
}
