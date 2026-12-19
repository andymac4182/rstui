    // Arbitrary-length labels and dense but inline booking layouts.
    {
        use rstui_widgets::{AgendaIndex, CalendarEvent, DayView, EventCard, MonthView, WeekView};
        let label = "meeting ".repeat(160);
        let events: Vec<_> = (0..512)
            .map(|i| CalendarEvent::new(i, label.as_str())
                .with_day((i / 16) as i64)
                .with_span(540, 675)
                .with_location(label.as_str()))
            .collect();
        let index = AgendaIndex::new(&events);
        paint!(index.view().offset(300));
        paint!(DayView::new(0).events(&events));
        paint!(WeekView::new(0, 7).events(&events));
        paint!(MonthView::new(2026, 2, 28, 4).events(&events));
        paint!(EventCard::new(&events[0]).day_label(label.as_str()));
    }
