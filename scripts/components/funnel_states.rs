    // Progress both across and down the screen, keeping text horizontal.
    {
        use rstui_widgets::{Funnel,FunnelStage};
        use rstui_core::{Color,Style};
        let stages=[FunnelStage::new(u64::MAX,"Visits"),FunnelStage::new(u64::MAX/2,"Opened"),FunnelStage::new(1,"Saved")];
        let style=Style::new().fg(Color::Green);
        paint!(Funnel::from_slice(&stages).horizontal().bar_style(style));
        paint!(Funnel::from_slice(&stages).horizontal().reversed().bar_style(style));
        paint!(Funnel::from_slice(&stages).reversed().bar_style(style));
    }
