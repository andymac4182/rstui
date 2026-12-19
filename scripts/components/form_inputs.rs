fn form_inputs_updates() {
    use rstui_core::{Buffer, Color, Rect, Style, Widget};
    use rstui_widgets::{
        Choice, ComboState, Combobox, Crossing, FilterBar, FormState, RangeSlider, RangeState,
        RangeTick,
    };
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut form = FormState::new();
    form.append(10, 1, "Start");
    form.append(10, 2, "End");
    form.append(20, 3, "Duration");
    form.link(1, 2);
    form.link(2, 3);
    let now = std::time::Instant::now();
    let mut combo = ComboState::new([Choice::new(1, "one"), Choice::new(2, "two")])
        .multiple(true)
        .remote(true);
    combo.set_selected([2, 1]);
    let mut state = RangeState::new(0, 100, [30, 40, 50]).crossing(Crossing::Swap);
    let ticks = [
        RangeTick::new(0, "Low"),
        RangeTick::new(50, "Medium"),
        RangeTick::new(100, "High"),
    ];
    for i in 0..12 {
        let start = snapshot();
        form.move_group(10, i % 2);
        form.changed(1, true);
        for j in [1, 2, 3] {
            form.schedule_validation(j, now);
        }
        while let Some(check) = form.take_due(now) {
            assert!(form.finish_validation(&check, Ok(())));
        }
        let job = form.begin_submit().unwrap();
        assert!(form.finish_submit(&job, Ok(())));
        let request = combo.request();
        let option = if i % 2 == 0 {
            Choice::new(1, "one")
        } else {
            Choice::new(2, "two")
        };
        assert!(combo.receive(request, [option]));
        FilterBar::choices(&combo).render(area, &mut buf);
        Combobox::new(&combo).render(area, &mut buf);
        state.set(if i % 2 == 0 { 95 } else { 5 });
        RangeSlider::new(&state)
            .ticks(&ticks, Style::new())
            .segments(&[Style::new().fg(Color::Yellow)])
            .render(area, &mut buf);
        if i >= 3 {
            check_allocations(
                start,
                "linked validation, submit, remote selection and range editing",
            );
        }
    }
}
