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
