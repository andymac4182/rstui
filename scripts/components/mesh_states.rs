    // Dense geometry, including repeated observations that snap to the same cell.
    {
        use rstui_core::Style;
        use rstui_widgets::{Plot, PlotDot, PlotLayer, PlotMark, PlotMesh, PlotScale};
        let chart=Plot::new(PlotScale::linear(0.,399.),PlotScale::linear(0.,119.)).axes(false);
        let mut mesh=PlotMesh::default();
        mesh.prepare(chart.layout(area),(0..2048).map(|i| PlotDot::new(i,((i*139)%400) as f64,((i*13+i/400*27)%120) as f64,0)));
        mesh.triangulate();
        let layers=[
            PlotLayer::new(PlotMark::Voronoi(&mesh),Style::new()).symbol('·'),
            PlotLayer::new(PlotMark::Delaunay(&mesh),Style::new()).symbol('•'),
        ];
        paint!(chart.layers(&layers));
    }
