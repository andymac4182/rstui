fn surface_updates() {
    surface_case(false);
    surface_case(true);
}

fn surface_case(framed: bool) {
    use rstui_core::{Alignment, Buffer, Color, Rect, Style};
    use rstui_jsonui::tree::{CrossAlign, HitMap, Justify, TextVariant, UiNode};
    use rstui_widgets::RenderCache;
    let children = (0..512)
        .map(|i| UiNode::Row {
            children: vec![
                UiNode::Text {
                    spans: vec![
                        (format!("Report {i}\nStatus "), Style::new()),
                        ("synchronized\n".to_owned(), Style::new().fg(Color::Green)),
                    ],
                    align: Alignment::Left,
                    wrap: true,
                    variant: TextVariant::Body,
                },
                UiNode::Spacer,
                UiNode::Button {
                    id: "x".repeat(1 + i % 247),
                    label: "Review".to_owned(),
                    primary: true,
                    disabled: false,
                    focused: false,
                },
            ],
            justify: Justify::Start,
            align: CrossAlign::Center,
        })
        .collect();
    let body = UiNode::Column {
        children,
        justify: Justify::SpaceBetween,
        align: CrossAlign::Stretch,
    };
    let inner = UiNode::Scroll {
        child: Box::new(body),
        offset: 5,
    };
    // Adjacent windows share one buffer. A border in between needs two
    // simultaneously active windows, both reusable across width changes.
    let inner = if framed {
        UiNode::Card {
            title: Some("Review".to_owned()),
            child: Box::new(inner),
        }
    } else {
        inner
    };
    let mut tree = UiNode::Scroll {
        child: Box::new(inner),
        offset: 0,
    };
    let mut hits = HitMap::new();
    hits.prepare(&tree);
    let mut cache = RenderCache::new();
    let mut buf = Buffer::empty(Rect::new(4, 8, 400, 120));
    let mut draw = |offset: u16| {
        if let UiNode::Scroll { offset: o, .. } = &mut tree {
            *o = offset;
        }
        hits.clear();
        buf.reset();
        let area = Rect::new(4, 8, 400 - offset % 37, 120);
        cache.scope(|| {
            assert_eq!(
                tree.measure_height(area.width),
                1536 + 2 * u16::from(framed)
            );
            tree.render(area, &mut buf, &mut hits);
        });
        assert!(!hits.entries().is_empty());
        std::hint::black_box((&buf, hits.entries()));
    };
    draw(0);
    draw(37);
    let start = snapshot();
    for i in 0..100 {
        draw(i * 13);
    }
    check_allocations(
        start,
        "declarative text measurement, two nested scroll windows and changing control IDs",
    );
}
