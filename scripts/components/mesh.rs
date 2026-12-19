fn mesh_updates() {
    use rstui_core::{Buffer, Position, Rect, Style, Widget};
    use rstui_widgets::{Plot, PlotDot, PlotLayer, PlotMark, PlotMesh, PlotScale};
    let mut mesh = PlotMesh::default();
    let chart = Plot::new(PlotScale::linear(0., 399.), PlotScale::linear(0., 119.)).axes(false);
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    mesh.prepare(
        chart.layout(area),
        (0..8192).map(|i| {
            PlotDot::new(
                i,
                ((i * 337) % 400) as f64,
                ((i * 13 + i / 400 * 27) % 120) as f64,
                0,
            )
        }),
    );
    mesh.triangulate();
    let style = Style::new();
    let layers = [
        PlotLayer::new(PlotMark::Voronoi(&mesh), style),
        PlotLayer::new(PlotMark::Delaunay(&mesh), style),
    ];
    let mut render = |i: u16| {
        buf.reset();
        chart.layers(&layers).render(area, &mut buf);
        for x in 0..400 {
            std::hint::black_box(mesh.nearest(Position::new(x, i % 120)));
        }
        std::hint::black_box(&buf);
    };
    render(0);
    let start = snapshot();
    for i in 0..120 {
        render(i);
    }
    check_allocations(
        start,
        "8k nearest-site and Delaunay layers with 48k pointer lookups",
    );
}
