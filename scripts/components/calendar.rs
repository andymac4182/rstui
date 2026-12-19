fn calendar_updates() {
    use rstui_core::{Buffer, Position, Rect, Widget};
    use rstui_widgets::{AgendaIndex, CalendarEvent, DayView, RenderCache, WeekView};
    let label = "λ".repeat(4096);
    let events: Vec<_> = (0..100_000)
        .map(|i| {
            CalendarEvent::new(i, label.as_str())
                .with_day((i / 1024) as i64)
                .with_span(540, 600)
                .with_location(label.as_str())
        })
        .collect();
    let index = AgendaIndex::new(&events);
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let crowded = &events[..1024];
    RenderCache::new().scope(|| {
        let mut draw = |offset| {
            let view = index.view().offset(offset);
            assert_eq!(view.row_count(), 100_098);
            assert!(view.event_at(area, Position::new(1, 0)).is_some());
            view.render(area, &mut buf);
            DayView::new(0).events(crowded).render(area, &mut buf);
            WeekView::new(0, 7).events(crowded).render(area, &mut buf);
            std::hint::black_box(&buf);
        };
        draw(90_000);
        let start = snapshot();
        for i in 1..=32 {
            draw(90_000 + i);
        }
        check_allocations(
            start,
            "100k agenda scroll, pointer and 1,024 simultaneous events",
        );
    });
}
