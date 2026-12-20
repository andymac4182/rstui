fn flow_charts_updates() {
    use rstui_core::{Color, Position, Rect, Terminal, TestBackend};
    use rstui_widgets::{
        BarHit, RenderCache, Sankey, SankeyLink, SankeyNode, Treemap, TreemapTile, Waterfall,
        WaterfallStep,
    };
    let nodes: Vec<_> = (0..64)
        .map(|i| SankeyNode::new(if i % 2 == 0 { 0 } else { u16::MAX }, "node"))
        .collect();
    let mut links: Vec<_> = (0..32)
        .map(|i| SankeyLink::new(2 * i, 2 * i + 1, u64::MAX))
        .collect();
    let tiles: Vec<_> = (0..40)
        .map(|k| TreemapTile::new(k + 1, Color::Indexed(k as u8), "Store"))
        .collect();
    let steps = [
        WaterfallStep::delta(i64::MAX, "start"),
        WaterfallStep::delta(i64::MAX, "add"),
        WaterfallStep::total("total"),
    ];
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let left = Rect::new(0, 0, 200, 120);
    let top = Rect::new(200, 0, 200, 60);
    let lower = Rect::new(200, 60, 200, 60);
    RenderCache::new().scope(|| {
        let mut draw = |links: &[SankeyLink]| {
            let flow = Sankey::new(&nodes, links);
            let tree = Treemap::from_slice(&tiles);
            let water = Waterfall::from_slice(&steps);
            assert_eq!(flow.hit_test(left, Position::new(0, 0)), Some(0));
            assert_eq!(flow.hit_test(left, Position::new(199, 0)), Some(1));
            assert_eq!(tree.hit_test(top, Position::new(200, 0)), Some(39));
            assert_eq!(
                water.hit_test(lower, Position::new(345, 61)),
                Some(BarHit::Bar(2))
            );
            terminal
                .draw(|frame| {
                    frame.render_widget(flow, left);
                    frame.render_widget(tree, top);
                    frame.render_widget(water, lower);
                })
                .unwrap();
        };
        draw(&links);
        let start = snapshot();
        for n in 0..128 {
            links[n % 32].value = if n % 3 == 0 { u64::MAX / 2 } else { u64::MAX };
            draw(&links);
        }
        check_allocations(
            start,
            "sparse flow, treemap and waterfall frames and pointer targets",
        );
    });
}
