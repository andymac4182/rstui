    // Dense overlay. Match the 4,096-point CPU-counter workload.
    {
        use rstui_widgets::{BandPoint, Plot, PlotLayer, PlotMark, PlotScale};
        use rstui_core::{Color, Style};
        let points:Vec<_>=(0..4096).map(|i|{
            let x=f64::from(i);
            (x,52.+32.*(x*0.012).sin()+8.*(x*0.047).cos())
        }).collect();
        let band:Vec<_>=points.iter().map(|&(x,y)|BandPoint::new(x,y-7.,y+7.)).collect();
        let layers=[
            PlotLayer::new(PlotMark::Area(&points,0.),Style::new().fg(Color::Blue)),
            PlotLayer::new(PlotMark::Band(&band),Style::new().fg(Color::Cyan)),
            PlotLayer::new(PlotMark::Line(&points),Style::new().fg(Color::White)),
            PlotLayer::new(PlotMark::RuleY(80.),Style::new().fg(Color::Red)),
            PlotLayer::new(PlotMark::RuleX(2300.),Style::new().fg(Color::Yellow)),
        ];
        paint!(Plot::new(PlotScale::linear(0.,4095.),PlotScale::linear(0.,100.)).layers(&layers));
    }
    // Variable radii, overdraw, projected vectors and ridges.
    {
        use rstui_widgets::{Dodge, DotLayout, Plot, PlotDot, PlotLayer, PlotMark, PlotScale, PlotVector};
        use rstui_core::Style;
        let chart=Plot::new(PlotScale::linear(0.,1023.),PlotScale::linear(0.,255.)).axes(false);
        let mut cloud=DotLayout::default();
        cloud.prepare(chart.layout(area),(0..8192).map(|i|{
            PlotDot::new(i,((i*439)%1024) as f64,((i*57+i/1024*17)%256) as f64,(i%3) as u16)
        }),Dodge::Overlay);
        let vectors:Vec<_>=(0..128).map(|i|PlotVector::offset((f64::from(i*8),32.),(6.,22.))).collect();
        let density:Vec<_>=(0..1024).map(|i|(f64::from(i),(f64::from(i)*0.024).sin()+1.)).collect();
        let layers=[
            PlotLayer::new(PlotMark::Ridge(&density,110.,34.),Style::new()),
            PlotLayer::new(PlotMark::Dots(&cloud),Style::new()),
            PlotLayer::new(PlotMark::Arrows(&vectors),Style::new()),
        ];
        paint!(chart.layers(&layers));
    }
