    // Traverse a deep path and keep a selection on the far end of the tab strip visible.
    {
        use rstui_core::Line;
        use rstui_widgets::{Paragraph, RouteOutlet};
        let path: Vec<_> = (0..1024).map(|i| Line::raw(format!("Group {i}"))).collect();
        let sections: Vec<_> = (0..8192).map(|i| Line::raw(format!("Section {i}"))).collect();
        let text = ("Message ".repeat(50) + "\n").repeat(120);
        paint!(
            RouteOutlet::new(&path, Paragraph::plain(&text))
                .sections(&sections, sections.len() - 1)
        );
    }
