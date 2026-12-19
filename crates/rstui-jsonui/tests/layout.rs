//! Sizing, hit testing and scroll geometry must agree even when only a
//! small translated rectangle of the document is visible.
use rstui_core::{Alignment, Buffer, Color, Position, Rect, Style};
use rstui_jsonui::tree::{CrossAlign, HitMap, Justify, TextVariant, UiNode};
use rstui_widgets::RenderCache;

fn action(id: &str, label: &str) -> UiNode {
    UiNode::Button {
        id: id.to_owned(),
        label: label.to_owned(),
        primary: false,
        disabled: false,
        focused: false,
    }
}
fn text() -> UiNode {
    UiNode::Text {
        spans: vec![
            ("ui\nca".to_owned(), Style::new()),
            ("talog\n\n".to_owned(), Style::new().fg(Color::Green)),
        ],
        align: Alignment::Left,
        wrap: true,
        variant: TextVariant::Body,
    }
}
fn bounds(node: &UiNode, area: Rect) -> Vec<Rect> {
    let mut buf = Buffer::empty(area);
    let mut hits = HitMap::new();
    node.render(area, &mut buf, &mut hits);
    hits.entries().iter().map(|e| e.area).collect()
}

#[test]
fn main_alignment_and_cross_axis_positions_match_pointer_targets() {
    for (justify, starts, widths) in [
        (Justify::Start, [0, 2], [2, 4]),
        (Justify::Center, [4, 6], [2, 4]),
        (Justify::End, [8, 10], [2, 4]),
        (Justify::SpaceBetween, [0, 10], [2, 4]),
        (Justify::SpaceAround, [2, 8], [2, 4]),
        (Justify::SpaceEvenly, [2, 7], [2, 4]),
        (Justify::Stretch, [0, 6], [6, 8]),
    ] {
        for (align, y, h) in [
            (CrossAlign::Start, 0, 1),
            (CrossAlign::Center, 2, 1),
            (CrossAlign::End, 4, 1),
            (CrossAlign::Stretch, 0, 5),
        ] {
            let row = UiNode::Row {
                children: vec![action("a", "OK"), action("b", "Save")],
                justify,
                align,
            };
            assert_eq!(
                bounds(&row, Rect::new(3, 5, 14, 5)),
                [
                    Rect::new(3 + starts[0], 5 + y, widths[0], h),
                    Rect::new(3 + starts[1], 5 + y, widths[1], h)
                ]
            );
        }
    }
    let column = UiNode::Column {
        children: vec![action("a", "Go"), UiNode::Spacer, action("b", "Save")],
        justify: Justify::Start,
        align: CrossAlign::End,
    };
    assert_eq!(
        bounds(&column, Rect::new(4, 7, 12, 8)),
        [Rect::new(14, 7, 2, 1), Rect::new(12, 14, 4, 1)]
    );
}

#[test]
fn narrow_rows_reserve_short_labels_before_wrapping_the_long_ones() {
    let area = Rect::new(0, 0, 7, 8);
    let node = UiNode::Row {
        children: vec![action("left", "<"), text(), action("right", "=>")],
        justify: Justify::Start,
        align: CrossAlign::End,
    };
    assert_eq!(node.measure_width(), 10);
    assert_eq!(node.measure_height(area.width), 5);
    assert_eq!(
        bounds(&node, area),
        [Rect::new(0, 7, 1, 1), Rect::new(5, 7, 2, 1)]
    );
    let mut buf = Buffer::empty(area);
    node.render_read_only(area, &mut buf);
    let at = |x, y| buf.get(Position::new(x, y)).unwrap();
    assert_eq!(at(1, 3).symbol, 'u');
    assert_eq!(at(1, 4).symbol, 'c');
    assert_eq!(at(3, 4).symbol, 't');
    assert_eq!(at(3, 4).fg, Color::Green);
    assert_eq!(at(1, 5).symbol, 'l');
    assert_eq!(
        bounds(&node, Rect::new(0, 0, 1, 1)),
        [Rect::new(0, 0, 1, 1)]
    );
}

#[test]
fn clipping_scroll_and_reusing_prepared_ids_match_a_full_document() {
    let children = (0..140)
        .map(|i| UiNode::Row {
            children: vec![
                action(&"x".repeat(i % 53 + 1), "Read"),
                text(),
                action("again", "More"),
            ],
            justify: Justify::SpaceBetween,
            align: CrossAlign::End,
        })
        .collect();
    let child = UiNode::Column {
        children,
        justify: Justify::Start,
        align: CrossAlign::Stretch,
    };
    let width = 20;
    let mut full = Buffer::empty(Rect::new(0, 0, width, child.measure_height(width)));
    let mut all = HitMap::new();
    child.render(full.area(), &mut full, &mut all);
    assert_eq!(all.entries().len(), 280);
    let mut surface = UiNode::Scroll {
        child: Box::new(UiNode::Scroll {
            child: Box::new(child),
            offset: 7,
        }),
        offset: 0,
    };
    let mut cache = RenderCache::new();
    let mut hits = HitMap::new();
    hits.prepare(&surface);
    let area = Rect::new(7, 1, width, 16);
    let clip = Rect::new(9, 3, width - 3, 14);
    let mut buf = Buffer::empty(clip);
    for start in [90, 3, 0, 511, 19, 31, 147, 0, 555] {
        if let UiNode::Scroll { offset, .. } = &mut surface {
            *offset = start;
        }
        buf.reset();
        hits.clear();
        cache.scope(|| surface.render(area, &mut buf, &mut hits));
        for p in clip.positions() {
            let q = Position::new(p.x - area.x, p.y - area.y + start + 7);
            assert_eq!(hits.at(p), all.at(q));
            if let Some(expected) = full.get(q) {
                assert_eq!(buf.get(p), Some(expected));
            } else {
                assert_eq!(buf.get(p).unwrap().symbol, ' ');
            }
        }
        assert!(
            hits.entries()
                .iter()
                .all(|e| e.area.intersection(clip) == e.area)
        );
    }
    hits.clear();
    hits.push("manual".to_owned(), clip);
    assert_eq!(hits.at(clip.position()), Some("manual"));
    hits.clear();
    hits.prepare(&surface);
    let changed = action("new", "new");
    changed.render(clip, &mut buf, &mut hits);
    assert_eq!(hits.at(clip.position()), Some("new"));
}
