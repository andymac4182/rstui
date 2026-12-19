    {
        use rstui_core::{Color, Size, Style};
        use rstui_widgets::JsonCanvas;
        let image=JsonCanvas::new(json_canvas_demo::CANVAS)
            .style(Style::new().fg(Color::Cyan))
            .prepare(Size::new(w.saturating_add(100),h.saturating_add(30)));
        paint!(image.view().offset((45,15)));
    }
