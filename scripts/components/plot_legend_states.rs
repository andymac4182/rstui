    {
        use rstui_widgets::{LegendItem, PlotLegend};
        let entries: Vec<_> = (0..10_000)
            .map(|i| LegendItem::new(i, "Network latency", rstui_core::Style::new())
                .value("137 ms").visible(i % 5 != 0))
            .collect();
        paint!(PlotLegend::new(&entries).window(0, Some(9_999)));
    }
