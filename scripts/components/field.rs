fn field_updates() {
    use rstui_core::{Buffer, Position, Rect, Style, Widget};
    use rstui_widgets::{
        FieldBand, FieldMode, MapProjection, Plot, PlotField, PlotLayer, PlotMark,
    };
    let mut bins = PlotField::default();
    let mut density = PlotField::default();
    let mut path = Vec::new();
    let projection = MapProjection::web_mercator();
    let [x, y] = projection.scales();
    let chart = Plot::new(x, y).axes(false);
    let area = Rect::new(0, 0, 400, 120);
    let body = chart.layout(area);
    let mut buf = Buffer::empty(area);
    let style = Style::new();
    let bands = [
        FieldBand::new(0.2, '░', style),
        FieldBand::new(1., '▒', style),
        FieldBand::new(2., '█', style),
    ];
    let mut render = |i: usize| {
        path.clear();
        let longitude = 165. + i as f64;
        projection.append([(longitude, 32.), (-175., 45.), (-162., 56.)], &mut path);
        let points = || {
            (0..16_384usize).map(|k| {
                (
                    ((k * 353 + i) % 360) as f64 - 180.,
                    ((k * 13 + k / 360) % 300) as f64 - 150.,
                )
            })
        };
        bins.hex_bins(body, points(), 7);
        density.density(body, points(), 5);
        assert!(bins.palette(&bands, FieldMode::Filled));
        assert!(density.palette(&bands, FieldMode::Contours));
        let layers = [
            PlotLayer::new(PlotMark::Field(&bins), style),
            PlotLayer::new(PlotMark::Field(&density), style),
            PlotLayer::new(PlotMark::Segments(&path), style),
        ];
        buf.reset();
        chart.layers(&layers).render(area, &mut buf);
        std::hint::black_box(density.value_at(Position::new(171, 10)));
        std::hint::black_box(bins.hit_test(Position::new(172, 12)));
        std::hint::black_box(&buf);
    };
    for i in 0..20 {
        render(i);
    }
    let start = snapshot();
    for i in 0..20 {
        render(i);
    }
    check_allocations(
        start,
        "16k points reprojected, binned, smoothed, recolored and picked",
    );
}
