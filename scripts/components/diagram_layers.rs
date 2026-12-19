fn diagram_layers_updates() {
    use rstui_core::{Buffer, Color, Position, Rect, Size, Style, Widget};
    use rstui_widgets::{JsonCanvas, Mermaid, Structurizr};
    let graph = "graph LR\nA[Queue] --> B[Build]\nclick B \"worker\"";
    let size = Size::new(600, 150);
    let mermaid = Mermaid::new(graph).prepare(size);
    let canvas = JsonCanvas::new(json_canvas_demo::CANVAS).prepare(size);
    let structure = Structurizr::new(structurizr_demo::WORKSPACE).prepare(size);
    let ai = rstui_ai::diagram::Diagram::new(graph);
    let assistant = ai.prepare(size);
    let area = Rect::new(0, 0, 400, 120);
    let mut screen = Buffer::empty(area);
    // No shared scope. Count first use, movement, clipping, scrolling,
    // link traversal and changing the selected node's style.
    assert_eq!(mermaid.links()[0].href, "worker");
    assert_eq!(assistant.links()[0].href, "worker");
    assert!(!canvas.links().is_empty());
    let start = snapshot();
    for i in 0..128 {
        screen.reset();
        let window = Rect::new(i % 4, i % 3, 400, 120);
        let position = Position::new(i, i % 31);
        for image in [&mermaid, &assistant, &canvas, &structure] {
            let view = image
                .view()
                .offset(position)
                .highlight_link(0, Style::new().fg(Color::Indexed(i as u8)));
            if !image.links().is_empty() {
                let offset = view.reveal_link(0, window).unwrap();
                let revealed = view.offset(offset);
                let region = revealed
                    .link_regions(window)
                    .find(|r| r.index == 0)
                    .unwrap();
                assert_eq!(revealed.link_at(region.rect.position(), window), Some(0));
            }
            view.render(window, &mut screen);
            std::hint::black_box(&screen);
        }
    }
    check_allocations(
        start,
        "prepared diagrams, moving windows and pointer targets",
    );
}
