use super::*;
use DateRangeField::*;
use rstui_core::{Buffer, Color, Position, Rect, Style, Widget};

fn state() -> DateRangeState {
    let months = [
        CalendarMonth::new(2028, 1, 31, 6, -30),
        CalendarMonth::new(2028, 2, 29, 2, 1),
        CalendarMonth::new(2028, 3, 31, 3, 30),
    ];
    DateRangeState::new(months, 28..=31).unwrap()
}

#[test]
fn leap_day_preview_and_cancel_restore_both_endpoints() {
    let mut s = state();
    assert!(s.set_times(23 * 60, 60, 30));
    let original = s.value();
    assert!(original.contains(28, 23 * 60));
    assert!(original.contains(29, 0));
    assert!(original.contains(31, 60));
    assert!(!original.contains(31, 61));
    assert!(!original.contains(29, 1440));
    assert!(s.key(KeyCode::Right.into()));
    assert_eq!(s.value().start, 29);
    assert!(s.key(KeyCode::Down.into()));
    assert_eq!(
        s.value(),
        DateRangeValue {
            start: 36,
            end: 36,
            times: Some((1380, 1380))
        }
    );
    assert_eq!(s.committed(), original);
    assert!(s.key(KeyCode::Up.into()));
    assert_eq!(s.value().end, 31);
    assert_eq!(s.value().times, original.times);
    assert!(s.key(KeyCode::Esc.into()));
    assert_eq!(s.value(), original);
    assert!(!s.key(KeyCode::Esc.into()));
    s.open(End);
    s.key(KeyCode::PageUp.into());
    assert_eq!(
        s.value(),
        DateRangeValue {
            start: 2,
            end: 2,
            times: Some((60, 60))
        }
    );
    s.key(KeyCode::Enter.into());
    assert_eq!(s.committed(), s.value());
    assert!(!s.is_open());
}

#[test]
fn pages_step_between_months_and_tabs_pass_focus_back_to_the_form() {
    let mut s = state();
    assert!(s.set(0..=60, 1));
    s.key(KeyCode::PageDown.into());
    assert_eq!(s.value().start, 29);
    assert!(s.key(KeyCode::Tab.into()));
    assert_eq!(s.field(), End);
    assert_eq!(s.committed().start, 29);
    s.key(KeyCode::PageUp.into());
    assert_eq!(s.value().end, 29);
    assert!(!s.key(KeyCode::Tab.into()));
    assert!(!s.is_open());
    assert!(s.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT)));
    assert_eq!(s.field(), Start);
    assert!(!s.key(KeyCode::BackTab.into()));
    assert!(!s.open(StartTime));
    assert!(!s.key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT)));
    let mut key = KeyEvent::from_code(KeyCode::Right);
    key.kind = KeyEventKind::Release;
    assert!(!s.key(key));
    assert!(s.set_times(120, 120, 15));
    assert!(s.key(KeyCode::Tab.into()));
    assert_eq!(s.field(), StartTime);
    s.key(KeyCode::PageDown.into());
    assert_eq!(s.value().times, Some((240, 240)));
    s.key(KeyCode::Home.into());
    assert_eq!(s.value().times, Some((0, 120)));
    s.key(KeyCode::End.into());
    assert_eq!(s.value().times, Some((1425, 1425)));
    assert!(!s.set_times(1, 1, 0));
    assert!(s.is_open());
    s.cancel();
    assert_eq!(s.value().times, Some((120, 120)));
    assert!(s.set(1..=1, 1));
    assert_eq!(s.field(), Start);
    assert!(s.value().contains(1, 1439));
}

#[test]
fn validate_once_and_never_overflow_the_signed_day_axis() {
    let a = CalendarMonth::new(2028, 2, 29, 2, 1);
    for m in [
        CalendarMonth::new(2028, 3, 31, 3, 31),
        CalendarMonth::new(2028, 3, 31, 4, 30),
        CalendarMonth::new(2028, 3, 0, 3, 30),
        CalendarMonth::new(2028, 3, 32, 3, 30),
        CalendarMonth::new(2028, 3, 31, 3, i64::MAX),
    ] {
        assert!(DateRangeState::new([a, m], 2..=2).is_none());
    }
    assert!(DateRangeState::new([], 0..=1).is_none());
    assert!(DateRangeState::new([a], 0..=2).is_none());
    let mut s = state();
    assert!(!s.set(RangeInclusive::new(5, 3), 1));
    assert!(!s.set_times(16, 30, 15));
    assert!(!s.set_times(1440, 0, 1));
    assert!(s.set(1..=1, 1));
    assert!(!s.set_times(15, 0, 1));
    for first in [i64::MIN, i64::MAX - 28] {
        let mut edge = DateRangeState::new(
            [CalendarMonth {
                first_day: first,
                ..a
            }],
            first..=first + 28,
        )
        .unwrap();
        for _ in 0..10 {
            edge.key(KeyCode::Up.into());
        }
        assert_eq!(edge.value().start, first);
        edge.open(End);
        for _ in 0..10 {
            edge.key(KeyCode::Down.into());
        }
        assert_eq!(edge.value().end, first + 28);
    }
}

#[test]
fn the_open_panel_owns_clicks_even_when_it_covers_a_field() {
    let mut s = state();
    s.set_times(23 * 60 + 45, 0, 15);
    let screen = Rect::new(5, 10, 25, 14);
    let area = Rect::new(6, 10, 23, 2);
    let mut buf = Buffer::empty(screen);
    s.open(Start);
    let menu = DateRangePicker::new(&s)
        .first_weekday(1)
        .range_style(Style::new().bg(Color::Blue))
        .selected_style(Style::new().bg(Color::Red));
    menu.render(area, &mut buf);
    assert_eq!(menu.height(49), 1);
    assert_eq!(menu.height(area.width), 2);
    let under = menu.field_rect(area, End).position();
    assert_eq!(menu.hit(area, screen, under), Some(DateRangeHit::Panel));
    let hits: Vec<_> = screen
        .positions()
        .filter_map(|pos| match menu.hit(area, screen, pos)? {
            DateRangeHit::Day(day) => {
                let cell = buf.get(pos).unwrap();
                if day == 28 {
                    assert_eq!(cell.bg, Color::Red)
                }
                if day == 29 {
                    assert_eq!(cell.bg, Color::Blue)
                }
                Some(day)
            }
            _ => None,
        })
        .collect();
    assert_eq!(hits.len(), 58);
    assert_eq!(hits[57], 29);
    assert!(s.choose(DateRangeHit::Day(hits[57])));
    assert_eq!(s.committed().start, 29);
    assert!(!s.is_open());
    let menu = DateRangePicker::new(&s);
    let field = menu.field_rect(area, StartTime).position();
    let hit = menu.hit(area, screen, field).unwrap();
    assert!(s.choose(hit));
    assert!(!s.choose(DateRangeHit::Minute(4)));
    let menu = DateRangePicker::new(&s);
    let hit = menu
        .hit(area, screen, Position::new(field.x, field.y + 8))
        .unwrap();
    assert_eq!(hit, DateRangeHit::Minute(1425));
    assert!(s.choose(hit));
    assert_eq!(s.committed().times, Some((1425, 0)));
}

#[test]
fn clipped_fields_at_grid_edges_are_total_and_visible_highlights_are_clickable() {
    let mut s = state();
    s.set_times(240, 540, 5);
    let screen = Rect::new(65500, 65528, 35, 7);
    for field in [Start, StartTime, End, EndTime] {
        s.open(field);
        let widget = DateRangePicker::new(&s);
        for width in [0, 1, 6, 11, 17, 18, 22, 23, 35] {
            for y in screen.top()..screen.bottom() {
                let area = Rect::new(screen.left(), y, width, 1);
                let mut b = Buffer::empty(screen);
                widget.render(area, &mut b);
                let rect = widget.field_rect(area, field);
                if width == 0 {
                    assert!(rect.is_empty());
                    continue;
                }
                assert!(!rect.is_empty());
                assert_eq!(
                    widget.hit(area, screen, rect.position()),
                    Some(DateRangeHit::Field(field))
                );
                if field.time() {
                    let minutes = s.value().point(field.end()).1;
                    assert!(screen.positions().any(
                        |p| widget.hit(area, screen, p) == Some(DateRangeHit::Minute(minutes))
                    ));
                }
                assert!(screen.positions().all(|p| !matches!(
                    widget.focused(false).hit(area, screen, p),
                    Some(DateRangeHit::Minute(_) | DateRangeHit::Day(_) | DateRangeHit::Panel)
                )));
            }
        }
    }
}
