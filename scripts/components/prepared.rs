// Check cache reuse separately. None of these samples contribute to the
// direct widget measurements, even when the cache warms up.
fn prepared() {
    use rstui_code::{Diff, DiffCache};
    use rstui_core::{Buffer, Rect, Widget, WidgetCache};
    use rstui_widgets::{JsonCanvas, Markdown, MarkdownCache, Mermaid, Structurizr};

    let area = Rect::new(0, 0, 400, 120);
    let mut screen = Buffer::empty(area);
    let mut reference = Buffer::empty(area);
    macro_rules! replay {
        ($widget:expr) => {{
            let cache = WidgetCache::new();
            reference.reset();
            $widget.render(area, &mut reference);
            cache.render(0, area, &mut screen, || $widget);
            let start = snapshot();
            for _ in 0..20 {
                screen.reset();
                cache.render(0, area, &mut screen, || $widget);
                assert_eq!(screen.cells(), reference.cells());
            }
            check_allocations(start, stringify!($widget));
        }};
    }
    // Each short chart must be able to change while the viewport is
    // resizing. Include the first parse and all tiny-screen placeholders,
    // outside the scope that owns the shared cache.
    let mut checked = 0;
    for &(kind, source) in mermaid_demo::DIAGRAMS {
        let model = (kind == "flowchart").then(|| Mermaid::parse(source).unwrap());
        for (w, h) in [(1, 2), (6, 4), (25, 7), (48, 11), (60, 16), (85, 32), (137, 55), (400, 120)] {
            let rect = Rect::new(0, 0, w, h);
            let mut direct = Buffer::empty(rect);
            let start = snapshot();
            Mermaid::new(source).render(rect, &mut direct);
            check_allocations(start, kind);
            if let Some(graph) = &model {
                let mut borrowed = Buffer::empty(rect);
                let start = snapshot();
                Mermaid::from_graph(graph).render(rect, &mut borrowed);
                check_allocations(start, "Mermaid::from_graph");
                assert_eq!(direct.cells(), borrowed.cells());
            }
            if w == 400 {
                assert!(direct.cells().iter().any(|c| c.symbol != ' '), "{kind}");
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 22);

    // Hit tests must not build an owned graph, region list or raster on
    // every pointer move. Compare raw and parsed forms with the registry.
    let clickable = "graph LR\nA[Agent] -->|run| B{Tool?}\nB --> C[Answer]\nclick A \"#ask\"\nclick C \"#reply\"";
    let model = Mermaid::parse(clickable).unwrap();
    let raw = Mermaid::new(clickable);
    let borrowed = Mermaid::from_graph(&model);
    let regions = raw.link_regions(area);
    assert_eq!(regions.len(), 2);
    let start = snapshot();
    for region in &regions {
        let pos = region.rect.position();
        for widget in [&raw, &borrowed] {
            assert_eq!(widget.link_at(pos, area), Some(region.index));
            assert_eq!(widget.link_at(area.position(), area), None);
        }
    }
    check_allocations(start, "Mermaid::link_at");
    // These are ordinary borrowed-source widgets. Include layout, focus,
    // clipping and hit testing. Only the comparison document is prepared.
    for source in [markdown_demo::DOC, markdown_links_demo::DOC] {
        for (w,h) in [(1,2),(6,4),(25,7),(48,11),(60,16),(85,32),(137,55),(400,120)] {
            let rect=Rect::new(0,0,w,h);
            let md=Markdown::new(source).diagrams(true).focused_link(1);
            let document=md.prepare(w);
            let mut actual=Buffer::empty(rect);
            let mut expected=Buffer::empty(rect);
            for top in [0,document.line_count()/2,document.line_count().saturating_sub(1),usize::MAX] {
                actual.reset();
                expected.reset();
                document.view(top).render(rect,&mut expected);
                let start=snapshot();
                let view=md.clone().scroll_rows(top);
                assert_eq!(view.line_count(w),document.line_count());
                for region in document.link_regions(rect,top) {
                    assert_eq!(view.link_at(region.rect.position(),rect),Some(region.index));
                }
                view.render(rect,&mut actual);
                check_allocations(start,"Markdown direct");
                assert_eq!(expected.cells(),actual.cells(),"Markdown {w}x{h} offset {top}");
            }
        }
    }
    replay!(Mermaid::new(mermaid_demo::DIAGRAMS[0].1));
    replay!(Structurizr::new(structurizr_demo::WORKSPACE));
    replay!(JsonCanvas::new(json_canvas_demo::CANVAS));

    // Exercise a clipped first message, complete turns and a streaming
    // tail. Repeated reducer syncs must reuse the completed rows too.
    let turns = (0..40)
        .map(|i| {
            let text = if i == 39 {
                "Ready"
            } else {
                "Review **results**\n\n- one\n- two"
            };
            rstui_ai::UiMessage::from_value(&serde_json::json!({
                "id": i.to_string(), "role": "assistant", "parts": [{"type": "text", "text": text}]
            }))
        })
        .collect::<Vec<_>>();
    let mut cache = rstui_ai::ConversationCache::new();
    let mut scroll = rstui_core::ScrollState::new();
    cache.sync_rows(&turns, area.width);
    for offset in [0, 1, 2, 22, 175, 201] {
        scroll.set_offset(offset);
        let transcript = rstui_ai::Conversation::new(&turns, &scroll);
        reference.reset();
        transcript.clone().render(area, &mut reference);
        screen.reset();
        let start = snapshot();
        cache.sync_rows(&turns, area.width);
        transcript.cache(&cache).render(area, &mut screen);
        check_allocations(start, "Conversation sync and scroll");
        assert_eq!(screen.cells(), reference.cells());
    }

    // Compare moving viewports against uncached output, including styles.
    let document = "# Header\n\nSome **bold** [text](/read).\n\n".repeat(100);
    let indexed = Markdown::new(document.as_str()).prepare(area.width);
    let patch = format!("@@ -1,100 +1,100 @@\n{}", "-old\n+new\n".repeat(100));
    let diff = DiffCache::new();
    let markdown = MarkdownCache::new();
    for offset in 0..20 {
        let md = Markdown::new(document.as_str()).scroll(offset);
        let change = Diff::new(patch.as_str()).scroll(usize::from(offset));
        reference.reset();
        md.clone().render(area, &mut reference);
        screen.reset();
        let start = snapshot();
        let cached = md.cache(&markdown);
        cached.clone().render(area, &mut screen);
        // A matching point on a link, a miss and a point far
        // down the viewport. The first paint already built the index.
        for row in [0, 1, 2, 3, 119] {
            for x in [0, 10, 11, 13, 399] {
                let point = rstui_core::Position::new(x, row);
                let expected = indexed.link_at(point, area, usize::from(offset));
                assert_eq!(cached.with_link_at(point, area, |index, href| {
                    assert_eq!(href, "/read");
                    index
                }), expected);
            }
        }
        if offset > 0 {
            check_allocations(start, "Markdown scroll");
        }
        assert_eq!(screen.cells(), reference.cells());
        reference.reset();
        let start = snapshot();
        change.clone().render(area, &mut reference);
        check_allocations(start, "Diff direct scroll");
        screen.reset();
        let start = snapshot();
        change.cache(&diff).render(area, &mut screen);
        if offset > 0 {
            check_allocations(start, "Diff scroll");
        }
        assert_eq!(screen.cells(), reference.cells());
    }

    // A large patch exceeds the shared cache limit. Counting without a
    // prepared layout, then counting and drawing with one, must be cheap
    // even when the viewport straddles files or falls past the last row.
    let patch = format!(
        "--- a/data\n+++ b/data\n@@ -1,7000 +1,7000 @@\n{}--- a/end\n+++ b/end\n@@ -1 +1 @@\n-x\n+y\n",
        "-some old entry\n+some new entry\n".repeat(7_000)
    );
    for (split, total) in [(false, 14_006), (true, 7_005)] {
        let build = || {
            let d = Diff::new(patch.as_str()).min_number_width(3);
            if split { d.side_by_side() } else { d }
        };
        let start = snapshot();
        assert_eq!(build().row_count(area.width), total);
        check_allocations(start, "Large Diff row count");
        build().cache(&diff).render(area, &mut screen);
        for offset in [5, 2_047, total - 50, total + 1, usize::MAX] {
            reference.reset();
            build().scroll(offset).render(area, &mut reference);
            screen.reset();
            let start = snapshot();
            let view = build().scroll(offset).cache(&diff);
            assert_eq!(view.row_count(area.width), total);
            view.render(area, &mut screen);
            check_allocations(start, "Large Diff scroll and row count");
            assert_eq!(screen.cells(), reference.cells());
        }
    }
}

fn check_allocations(start: rstui_devtools::alloc::AllocSnapshot, label: &str) {
    let end = snapshot();
    assert_eq!(start.total_allocs, end.total_allocs, "{label} allocated");
    assert_eq!(start.total_bytes, end.total_bytes, "{label} grew storage");
}
