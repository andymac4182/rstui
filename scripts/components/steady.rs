// Verify whole operations too, including construction and changing inputs.
// Keep these counts independent of the per-implementation allocation CSV.
fn steady() {
    use rstui_core::{Buffer, Cell, Color, Rect, Style, Widget};
    use rstui_widgets::canvas::{Marker, Points};
    use rstui_widgets::{Canvas, JsonCanvas, Markdown, Mermaid, RenderCache, Structurizr};

    let area = Rect::new(0, 0, 400, 120);
    let mut actual = Buffer::empty(area);
    let mut expected = Buffer::empty(area);
    let mut storage = RenderCache::new();
    let mut text = "## One\n\n[hit](a) and [next](b)\n\n**value**".to_owned();
    let source = "graph LR\n A --> B";
    let graph = Mermaid::parse(source).unwrap();
    let workspace = Structurizr::parse(structurizr_demo::WORKSPACE).unwrap();
    let parsed = JsonCanvas::parse(json_canvas_demo::CANVAS).unwrap();

    // Full update + measure + draw + diff. Only constructing the bounded
    // history and the terminal may allocate. Exercise both eviction ends.
    {
        use rstui_core::{Terminal, TestBackend};
        use rstui_widgets::{Channel, ChannelList, FeedHistory, MessageFeed, MessageRow};
        let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
        let mut history = FeedHistory::new(10_000);
        let post = MessageRow::Post { heading: "Mina", text: "中 • received\ncontinuation" };
        for _ in 0..10_000 { history.push(post); }
        for frame in 0..24 {
            let start = snapshot();
            if frame % 8 == 3 { history.scroll_by(-40); }
            if frame % 8 == 6 { history.latest(); }
            if history.following() { history.push(post); } else { history.prepend(post); }
            let split = 36 + (frame % 2) as u16;
            history.prepare(400 - split, 120);
            terminal.draw(|f| {
                let list = ChannelList::new(10_000, |i| Channel {
                    name: "# support", unread: i+frame, mentioned: i%2 == 0, muted: false
                }).selected(frame+9).offset(frame);
                f.render_widget(list, Rect::new(0,0,split,120));
                f.render_widget(MessageFeed::new(&history),Rect::new(split,0,400-split,120));
            }).unwrap();
            if frame > 1 { check_allocations(start, "10k rooms + changing message history at 400x120"); }
        }
    }
    for i in 0..12u16 {
        let other = i % 2 != 0;
        text.replace_range(3..6, if other { "Two" } else { "One" });
        let pane = Rect::new(3, 7, if other { 91 } else { 88 }, 29);
        let tint = if other { Color::Red } else { Color::Cyan };
        let style = Style::new().fg(tint);
        let layer = Cell {
            bg: tint,
            symbol: if other { 'x' } else { 'y' },
            ..Cell::EMPTY
        };
        // Draw the same keys over distinct underlying glyphs and styles.
        let draw = |buf: &mut Buffer| {
            Markdown::new(text.as_str())
                .scroll(i % 3)
                .focused_link(usize::from(other))
                .style(style)
                .render(pane, buf);
            rstui_code::Diff::new("@@ -1 +1 @@\n-before\n+after")
                .scroll((i % 3).into())
                .render(Rect::new(110, 3, pane.width, 9), buf);
            let other_pane = Rect::new(3, 49, 90, 30);
            *buf.get_mut(other_pane.position()).unwrap() = layer;
            Mermaid::new(source).render(other_pane, buf);
            Mermaid::from_graph(&graph)
                .style(style)
                .render(Rect::new(100, 49, 90, 30), buf);
            Structurizr::from_workspace(&workspace)
                .view(usize::from(other))
                .render(Rect::new(200, 0, 100, 40), buf);
            JsonCanvas::from_parsed(&parsed)
                .style(style)
                .render(Rect::new(310, 95, 104, 36), buf);
        };
        actual.reset();
        expected.reset();
        draw(&mut expected);
        let start = snapshot();
        storage.scope(|| draw(&mut actual));
        if i >= 2 {
            check_allocations(start, "changing, nested scoped widgets at 400x120");
        }
        assert_eq!(actual.cells(), expected.cells());

        for marker in [
            Marker::Braille,
            Marker::HalfBlock,
            Marker::Block,
            Marker::Dot,
        ] {
            let paint = |buf: &mut Buffer| {
                Canvas::default()
                    .x_bounds([0., 399.])
                    .y_bounds([0., 119.])
                    .marker(marker)
                    .paint(|ctx| {
                        ctx.draw(&Points {
                            coords: &[(i.into(), 12.), (390., 30.)],
                            color: tint,
                        });
                        ctx.layer();
                        ctx.draw(&Points {
                            coords: &[(300., i.into())],
                            color: Color::Green,
                        });
                        ctx.print_str(2., 2., "axis");
                    })
                    .render(area, buf);
            };
            actual.reset();
            expected.reset();
            paint(&mut expected);
            let start = snapshot();
            storage.scope(|| paint(&mut actual));
            if i != 0 {
                check_allocations(start, "moving 400x120 Canvas");
            }
            assert_eq!(actual.cells(), expected.cells());
        }
    }
}
