// Hit indexes owned by the app live outside the Widget implementation.
// Prepare the data before any measurement starts. Keep the query and the
// borrowed result inside the same sample boundary as the widget probes.
fn model_targets() {
    use rstui_core::{Buffer, Rect, Style, VirtualAxis};
    use rstui_jsonui::tree::{CrossAlign, HitMap, Justify, UiNode};
    use rstui_keymap::{Action, Keymap, Keymaps, ShortcutPreferences};
    use rstui_widgets::{
        AxisWindow, Dodge, DotLayout, Markdown, Plot, PlotDot, PlotField, PlotMesh, PlotScale,
        PolarPlot, SunNode, Sunburst,
    };

    let (w, h) = rstui_core::probe::grid(80, 16);
    let area = Rect::new(0, 0, w, h);
    let rows = VirtualAxis::uniform(1_000_000_000, 2);
    let window = AxisWindow::new(&rows, 810_000_000, usize::from(h));
    let text = "[item](#inbox)\n\n- [x] shipped\n\n".repeat(512);
    let doc = Markdown::new(text.as_str()).prepare(w);

    let mut profile = Keymap::new("Main");
    for i in 0..=u8::MAX {
        profile.bind(Action::Goto(i), &["ctrl+g"]);
    }
    let maps = Keymaps::from_maps(vec![profile]);
    let shortcuts = ShortcutPreferences::new(&maps);
    let buttons = UiNode::Column {
        children: (0..512)
            .map(|i| UiNode::Button {
                id: i.to_string(),
                label: "Review".to_owned(),
                primary: true,
                disabled: false,
                focused: false,
            })
            .collect(),
        justify: Justify::SpaceBetween,
        align: CrossAlign::Stretch,
    };
    let mut hits = HitMap::new();
    hits.prepare(&buttons);
    buttons.render(area, &mut Buffer::empty(area), &mut hits);

    let chart = Plot::new(PlotScale::linear(0., 399.), PlotScale::linear(0., 119.)).axes(false);
    let layout = chart.layout(area);
    let points = (0..8192).map(|i| {
        PlotDot::new(
            i,
            ((i * 139) % 400) as f64,
            ((i * 13 + i / 400 * 27) % 120) as f64,
            0,
        )
    });
    let mut dots = DotLayout::default();
    dots.prepare(layout, points.clone(), Dodge::Overlay);
    let mut mesh = PlotMesh::default();
    mesh.prepare(layout, points.take(2048));
    let mut bins = PlotField::default();
    bins.hex_bins(
        layout,
        (0..8192).map(|i| (((i * 139) % 400) as f64, ((i * 13) % 120) as f64)),
        7,
    );

    let step = PlotScale::linear(0., 1.);
    let radial = PolarPlot::new(step, step).layout(area);
    let mut tree = Sunburst::default();
    let nodes = (0..10_000).map(|i| {
        let depth = match (i % 2000, i % 100) {
            (0, _) => 0,
            (_, 1) => 1,
            _ => 2,
        };
        SunNode::new(i, depth, 1, Style::new())
    });
    tree.prepare(radial, nodes, Some(4000)).unwrap();
    // TARGET_QUERIES
}
