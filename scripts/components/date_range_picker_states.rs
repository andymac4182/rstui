    // Same-day and overnight previews, pointer selection and rollback.
    {
        use rstui_widgets::{CalendarMonth, DateRangeField, DateRangeHit, DateRangePicker, DateRangeState};
        let months = [
            CalendarMonth::new(2028, 2, 29, 2, 1),
            CalendarMonth::new(2028, 3, 31, 3, 30),
        ];
        let mut range = DateRangeState::new(months, 27..=30).unwrap();
        paint!(DateRangePicker::new(&range));
        assert!(range.set_times(1380, 60, 15));
        for field in [DateRangeField::Start, DateRangeField::EndTime] {
            assert!(range.open(field));
            assert!(range.key(KeyCode::Down.into()));
            let picker = DateRangePicker::new(&range);
            paint!(picker);
            let anchor = picker.field_rect(area, field).position();
            assert_eq!(picker.hit(area,area,anchor),Some(DateRangeHit::Field(field)));
            assert!(range.cancel());
        }
    }
