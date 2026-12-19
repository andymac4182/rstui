    // Borrow changing labels without constructing styled title vectors.
    {
        let labels = ["First", "Second", "Δ", "New", "Last"];
        paint!(rstui_widgets::Tabs::from_labels(&labels).selected(Some(3)));
        let many = ["Pending"; 256];
        paint!(rstui_widgets::Tabs::segmented_labels(&many, 240));
    }
