fn diff_scrolling_updates() {
    use rstui_code::{Diff, DiffRowKind, DiffSide};
    use rstui_core::{Buffer, Color, Position, Rect, Style, Widget};
    let rect = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(rect);
    let patch = "@@ -1 +1 @@\n-let n = 100;\n+let n = 110;\n".repeat(5000);
    let doc = Diff::new(patch).side_by_side().prepare(rect.width);
    assert_eq!(doc.row_count(), 10_000);
    let mut draw = |i: usize| {
        let start = i * 98;
        let view = doc
            .view(start)
            .highlight_row(start + 31, Style::new().bg(Color::Blue));
        let hit = view.hit_test(rect, Position::new(204, 31)).unwrap();
        assert_eq!(hit.side, DiffSide::New);
        assert_eq!(hit.kind, DiffRowKind::Replacement);
        assert_eq!(doc.hunk_at(hit.row), Some(start + 30));
        buf.reset();
        view.render(rect, &mut buf);
        std::hint::black_box(&buf);
    };
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(
        start,
        "prepared split diff jumps, highlights and hit tests without a shared cache",
    );
}
