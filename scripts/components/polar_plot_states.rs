    // 10k-node hierarchy, drilled into a selected branch and repainted
    // with a different highlight without flattening the tree again.
    {
        use rstui_widgets::{PlotScale,PolarPlot,PolarMark,PolarLayer,Sunburst,SunNode};
        use rstui_core::{Style,Modifier};
        let step=PlotScale::linear(0.,1.);
        let plot=PolarPlot::new(step,step).hole(0.12).sweep(0.1,-0.9);
        let style=Style::new();
        let rows=(0..10000).map(|i|{
            let depth=match (i%2000,i%100) {(0,_)=>0,(_,1)=>1,_=>2};
            SunNode::new(i,depth,1,style).symbol(if i%2==0 {'░'}else{'█'})
        });
        let mut tree=Sunburst::default();
        tree.prepare(plot.layout(area),rows,Some(4000)).unwrap();
        let layers=[PolarLayer::new(PolarMark::Sunburst(&tree,Some(4200)),style.add_modifier(Modifier::REVERSED))];
        paint!(plot.layers(&layers));
    }
