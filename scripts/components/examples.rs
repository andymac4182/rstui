fn examples_updates() {
    use rstui_core::{Buffer, Position, Rect, Widget};
    use rstui_widgets::{ExampleHit, ExampleMode, Markdown};
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let source = "## Option\n\n- [ ] Enabled\n\n> [!TIP]\n> Read [this](#option).\n\n".repeat(1024);
    let group = Markdown::new(source).prepare_examples(area.width, ExampleMode::Sections);
    let start = snapshot();
    for i in (0..group.len()).step_by(11) {
        let view = group.view(i);
        view.render(area, &mut buf);
        let Some(ExampleHit::Task(task)) = view.hit_test(area, Position::new(0, 1)) else {
            panic!()
        };
        assert!(task.byte.is_some());
        assert!(matches!(
            view.hit_test(area, Position::new(7, 4)),
            Some(ExampleHit::Link(_))
        ));
        assert!(matches!(
            view.hit_test(area, Position::ORIGIN),
            Some(ExampleHit::Tab(_))
        ));
    }
    check_allocations(start, "1,024 Markdown panels and interactive locations");
}
