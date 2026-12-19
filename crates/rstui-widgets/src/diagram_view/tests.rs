use super::*;
use crate::{JsonCanvas, Mermaid, RenderCache, Structurizr};
use rstui_core::{Cell, Color, Modifier};

const GRAPH: &str = "graph LR\nA[Start] --> B[Build] --> C[Done]\nclick A \"one\"\nclick B \"two\"\nclick C \"three\"";

#[test]
fn moving_a_cached_or_prepared_layer_preserves_contents_beneath_unpainted_cells() {
    let style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
    let block = Block::bordered()
        .title_str(" Diagram ")
        .bottom_title("Схема");
    let mut cache = RenderCache::new();
    macro_rules! check {
        ($w:expr) => {{
            let widget = $w.block(block.clone()).style(style);
            for (w, h) in [(1, 1), (3, 3), (66, 17), (400, 120)] {
                let displayed = widget.prepare(Size::new(w, h));
                for (x, y) in [(5, 3), (11, 14), (u16::MAX - w, u16::MAX - h)] {
                    let area = Rect::new(x, y, w, h);
                    for clip in [
                        area,
                        Rect::new(x.saturating_add(2), y.saturating_add(3), 42, 8),
                        Rect::new(0, 0, 3, 4),
                    ] {
                        let mut under = Cell::new('~');
                        under.apply_style(
                            Style::new()
                                .bg(Color::Indexed(x as u8))
                                .add_modifier(Modifier::ITALIC),
                        );
                        let mut expected = Buffer::filled(clip, under);
                        let mut actual = expected.clone();
                        let mut moved = expected.clone();
                        widget.clone().render(area, &mut expected);
                        displayed.view().render(area, &mut actual);
                        cache.scope(|| widget.clone().render(area, &mut moved));
                        assert_eq!(
                            expected.cells(),
                            actual.cells(),
                            "prepared area={area:?} clip={clip:?}"
                        );
                        assert_eq!(
                            expected.cells(),
                            moved.cells(),
                            "cached area={area:?} clip={clip:?}"
                        );
                    }
                }
            }
        }};
    }
    check!(Mermaid::new(GRAPH));
    check!(Mermaid::new("sequenceDiagram\nA->>B: Hello\nB-->>A: OK"));
    check!(Mermaid::new("unsupported"));
    check!(JsonCanvas::new(
        r#"{"nodes":[{"id":"a","type":"text","text":"One","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#
    ));
    check!(Structurizr::new(
        "workspace {\nmodel {\n a = person \"User\"\n b = softwareSystem \"API\"\n a -> b \"reads\"\n}\n}"
    ));
}

#[test]
fn pan_uses_the_same_rectangle_for_pixels_focus_and_clicks() {
    let graph = Mermaid::parse(GRAPH).unwrap();
    let pre = Mermaid::from_graph(&graph).block(Block::bordered());
    let raw = Mermaid::new(GRAPH).block(Block::bordered());
    let big = Rect::new(4, 6, 160, 52);
    let small = Rect::new(8, 13, 10, 5);
    let image = pre.prepare(big.size());
    assert_eq!(image.links(), raw.links());
    assert_eq!(pre.links(), raw.links());
    assert_eq!(image.links().len(), 3);
    assert_eq!(pre.link_regions(big), raw.link_regions(big));
    let view = image.view();
    assert_eq!(
        view.link_regions(big).collect::<Vec<_>>(),
        raw.link_regions(big)
    );
    assert_eq!(view.max_offset(small), Position::new(150, 47));
    assert_eq!(
        view.offset((u16::MAX, u16::MAX)).window(small),
        Rect::new(150, 47, 8, 3)
    );
    assert_eq!(view.reveal_link(99, small), None);
    assert_eq!(view.reveal_link(0, Rect::ZERO), None);
    let mut full = Buffer::empty(big);
    raw.render(big, &mut full);
    for i in 0..3 {
        let offset = view.reveal_link(i, small).unwrap();
        let focus = view
            .offset(offset)
            .highlight_link(i, Style::new().add_modifier(Modifier::REVERSED));
        assert_eq!(focus.reveal_link(i, small), Some(offset));
        let mut actual = Buffer::empty(small);
        focus.render(small, &mut actual);
        let node = focus.link_regions(small).find(|r| r.index == i).unwrap();
        for pos in small.positions() {
            if Block::bordered().inner(small).contains(pos) {
                let original = Position::new(
                    big.x + (pos.x - small.x) + offset.x,
                    big.y + (pos.y - small.y) + offset.y,
                );
                let mut expected = *full.get(original).unwrap();
                if node.rect.contains(pos) {
                    expected.apply_style(Style::new().add_modifier(Modifier::REVERSED));
                    assert_eq!(focus.link_at(pos, small), Some(i));
                }
                assert_eq!(*actual.get(pos).unwrap(), expected);
            } else {
                assert_eq!(focus.link_at(pos, small), None);
            }
        }
    }
}

#[cfg(feature = "cache-stats")]
#[test]
fn movement_and_clipping_reuse_the_raster_but_resize_and_style_miss() {
    let mut cache = RenderCache::new();
    let mut buffer = Buffer::empty(Rect::new(5, 8, 90, 40));
    cache.scope(|| {
        for i in 0..10 {
            Mermaid::new(GRAPH).render(Rect::new(i, i, 80, 25), &mut buffer);
        }
        Mermaid::new(GRAPH).render(Rect::new(7, 2, 81, 25), &mut buffer);
        Mermaid::new(GRAPH)
            .style(Style::new().fg(Color::Blue))
            .render(Rect::new(7, 2, 80, 25), &mut buffer);
    });
    let stats = cache.stats().diagrams;
    assert_eq!((stats.hits, stats.misses), (9, 3));
}

#[test]
fn prepared_canvas_uses_the_topmost_node_and_clips_link_fragments() {
    let input = r#"{"nodes":[
        {"id":"old","type":"link","url":"old","x":0,"y":0,"width":80,"height":30},
        {"id":"full","type":"link","url":"all","x":0,"y":0,"width":80,"height":30},
        {"id":"card","type":"text","text":"cover","x":20,"y":10,"width":40,"height":10},
        {"id":"small","type":"link","url":"child","x":30,"y":10,"width":10,"height":10}
    ]}"#;
    let area = Rect::new(4, 5, 81, 31);
    let canvas = JsonCanvas::parse(input).unwrap();
    for image in [
        JsonCanvas::new(input).prepare(area.size()),
        JsonCanvas::from_parsed(&canvas).prepare(area.size()),
    ] {
        assert_eq!(image.links().len(), 3);
        assert_eq!(image.links()[2].label, "small");
        assert_eq!(image.links()[2].href, "child");
        let view = image
            .view()
            .highlight_link(1, Style::new().bg(Color::Green));
        assert!(view.reveal_link(0, area).is_none());
        assert_eq!(view.link_regions(area).filter(|r| r.index == 1).count(), 4);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        for pos in area.positions() {
            let x = pos.x - area.x;
            let y = pos.y - area.y;
            let expected = if x >= 80 || y >= 30 {
                None
            } else if (10..20).contains(&y) && (30..40).contains(&x) {
                Some(2)
            } else if (10..20).contains(&y) && (20..60).contains(&x) {
                None
            } else {
                Some(1)
            };
            assert_eq!(view.link_at(pos, area), expected, "{pos:?}");
            assert_eq!(
                buf.get(pos).unwrap().bg == Color::Green,
                expected == Some(1)
            );
        }
        let small = Rect::new(9, 7, 6, 4);
        let offset = view.reveal_link(2, small).unwrap();
        assert_eq!(offset, Position::new(30, 10));
        assert_eq!(
            view.offset(offset).link_at(small.position(), small),
            Some(2)
        );
    }
}

#[test]
fn extreme_canvas_coordinates_keep_separated_link_targets() {
    let src = r#"{"nodes":[
        {"id":"left","type":"link","url":"first","x":-9223372036854775808,"y":0,"width":5,"height":5},
        {"id":"right","type":"link","url":"second","x":9223372036854775807,"y":0,"width":12,"height":5}
    ]}"#;
    let area = Rect::new(1, 1, 80, 12);
    let image = JsonCanvas::new(src).prepare(area.size());
    let regions: Vec<_> = image.view().link_regions(area).collect();
    assert_eq!(regions.len(), 2);
    assert!(regions[0].rect.right() < regions[1].rect.left());
    assert_eq!(image.view().link_at(Position::new(80, 3), area), Some(1));
}
