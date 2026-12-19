//! Pixel and pointer parity across uneven columns, clipped calendars and deep lists.
use rstui_core::{Buffer, Color, Position, Rect, Widget};
use rstui_widgets::{
    AgendaIndex, AgendaView, CalendarEvent, DayView, EventCard, MonthView, WeekView,
    event::{EventLayout, pack_day},
};

fn reference(events: &[&CalendarEvent<'_>]) -> Vec<EventLayout> {
    let mut timed: Vec<_> = events
        .iter()
        .filter(|e| !e.all_day())
        .map(|e| (e.start_min(), e.end_min(), e.id()))
        .collect();
    timed.sort_unstable();
    let mut layouts: Vec<EventLayout> = Vec::new();
    let mut ends = Vec::new();
    let mut first = 0;
    for (s, e, id) in timed {
        if ends.iter().all(|&end| end <= s) {
            first = layouts.len();
            ends.clear();
        }
        let free = ends.iter().position(|&end| end <= s).unwrap_or(ends.len());
        if free == ends.len() {
            ends.push(e)
        } else {
            ends[free] = e
        }
        layouts.push(EventLayout {
            id,
            start_min: s,
            end_min: e,
            column: free as u16,
            columns: 1,
        });
        for layout in &mut layouts[first..] {
            layout.columns = ends.len() as u16
        }
    }
    layouts
}

#[test]
fn logarithmic_lane_assignment_matches_a_linear_reference() {
    let mut seed = 23u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as u16
    };
    for count in [0, 1, 2, 3, 4, 7, 16, 17, 31, 256, 1_024] {
        for _ in 0..10 {
            let events: Vec<_> = (0..count)
                .map(|n| {
                    let start = (next() % 90) * 15;
                    CalendarEvent::new(n, "")
                        .with_span(start, start + next() % 180)
                        .with_all_day(next() % 7 == 0)
                })
                .collect();
            let refs: Vec<_> = events.iter().rev().collect();
            assert_eq!(pack_day(&refs), reference(&refs));
        }
    }
}

#[test]
fn day_boundaries_and_lane_positions_match_for_every_terminal_column() {
    let days = 7;
    for width in [7, 11, 13, 14, 39, 85, 146, 400, 401] {
        let area = Rect::new(5, 7, width, 12);
        let events: Vec<_> = (0..days)
            .flat_map(|day| {
                (0..8).map(move |lane| {
                    CalendarEvent::new(day * 10 + lane, "")
                        .with_day(day as i64)
                        .with_span(8 * 60, 18 * 60)
                        .with_color(Color::Indexed((day * 10 + lane) as u8))
                })
            })
            .collect();
        let view = WeekView::new(0, days as u16).hours(8, 18).events(&events);
        let mut b = Buffer::empty(area);
        view.clone().render(area, &mut b);
        let body = view.body(area);
        let mut total = 0;
        for day in 0..days {
            let slot = view.slot_rect(area, day as i64, 8 * 60, 18 * 60);
            total += slot.width;
            for x in slot.x..slot.right() {
                let point = Position::new(x, body.bottom() - 1);
                assert_eq!(view.slot_at(area, point).unwrap().0, day as i64);
                let id = view.event_at(area, point).unwrap();
                assert_eq!(id / 10, day);
                assert_eq!(b.get(point).unwrap().bg, Color::Indexed(id as u8));
            }
        }
        assert_eq!(total, body.width);
    }
}

#[test]
fn oversized_axes_and_events_are_clipped() {
    let area = Rect::new(u16::MAX - 5, 6, 5, 12);
    let mut buf = Buffer::empty(area);
    WeekView::new(i64::MAX, 7).render(area, &mut buf);
    let area = Rect::new(3, 5, 60, 10);
    let mut buf = Buffer::empty(area);
    let view = WeekView::new(i64::MAX, 2);
    assert_eq!(view.slot_at(area, Position::new(48, 9)), None);
    assert!(view.slot_rect(area, i64::MIN, 0, 60).is_empty());
    view.render(area, &mut buf);
    let first = CalendarEvent::new(1, "")
        .with_day(i64::MIN)
        .with_end_day(i64::MAX);
    assert_eq!(first.span_days(), u32::MAX);
    MonthView::new(2026, 2, 28, 4)
        .first_day(i64::MAX)
        .render(area, &mut buf);
}

#[test]
fn repeated_event_ids_keep_their_own_tint_and_text() {
    let events = [
        CalendarEvent::new(7, "A")
            .with_span(540, 600)
            .with_color(Color::Blue),
        CalendarEvent::new(7, "B")
            .with_span(600, 660)
            .with_color(Color::Red),
    ];
    let area = Rect::new(0, 0, 40, 12);
    let mut b = Buffer::empty(area);
    let day = DayView::new(0).events(&events).hours(9, 11);
    let slot = day.slot_rect(area, 600, 660);
    day.render(area, &mut b);
    let cell = b.get(Position::new(slot.x, slot.y)).unwrap();
    assert_eq!(cell.symbol, 'B');
    assert_eq!(cell.bg, Color::Red);
}

#[test]
fn indexed_agenda_matches_on_demand_rows_after_scrolling() {
    let events: Vec<_> = (0..137)
        .rev()
        .map(|i| {
            CalendarEvent::new(i, "🌙 Meeting")
                .with_day((i / 5) as i64)
                .with_span(600, 660)
                .with_location("west")
        })
        .collect();
    let index = AgendaIndex::new(&events);
    let area = Rect::new(5, 7, 76, 11);
    assert_eq!(index.row_for_day(18), Some(108));
    assert_eq!(index.row_for_day(40), None);
    assert_eq!(
        index.view().row_count(),
        AgendaView::new(&events).row_count()
    );
    for offset in [0, 1, 3, 77, 149, 164, usize::MAX] {
        let live = AgendaView::new(&events).offset(offset).selected(Some(70));
        let indexed = index.view().offset(offset).selected(Some(70));
        for y in area.y..area.bottom() {
            let p = Position::new(6, y);
            assert_eq!(indexed.row_rect(area, p), live.row_rect(area, p));
            assert_eq!(indexed.event_at(area, p), live.event_at(area, p));
        }
        let mut a = Buffer::empty(area);
        let mut b = Buffer::empty(area);
        live.render(area, &mut a);
        indexed.render(area, &mut b);
        assert_eq!(a.cells(), b.cells());
    }
}

#[test]
fn long_labels_cannot_overwrite_neighboring_panels() {
    let text = "λ".repeat(4_096);
    let event = CalendarEvent::new(1, text.as_str()).with_location(text.as_str());
    let full = Rect::new(0, 0, 120, 12);
    let area = Rect::new(13, 2, 21, 6);
    let mut buf = Buffer::empty(full);
    EventCard::new(&event)
        .day_label(text.as_str())
        .render(area, &mut buf);
    for pos in full.positions().filter(|&p| !area.contains(p)) {
        assert_eq!(buf.get(pos).unwrap().symbol, ' ');
    }
}
