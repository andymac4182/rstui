fn json_form_updates() {
    use rstui::{
        JsonForm,
        core::KeyCode,
        data::json::{json, to_writer},
    };
    let options: Vec<_> = (0..10_000).map(|i| format!("item-{i}")).collect();
    let mut form = JsonForm::new(&json!({
        "type":"object","properties":{
            "channel":{"type":"string","enum":options},
            "level":{"type":"number","minimum":0,"default":0.125},
            "notify":{"type":"boolean","default":false},
            "tags":{"type":"array","minItems":1,"maxItems":2,"items":{"enum":["code","ops","docs"]}}
        },"required":["channel","tags"]
    }))
    .unwrap();
    let channel = form.fields("channel").unwrap().start;
    let tags = form.fields("tags").unwrap().start;
    form.focus(channel);
    form.key(KeyCode::End);
    let mut out = Vec::with_capacity(256);
    use rstui_core::{Buffer, Rect, Widget};
    let area = Rect::new(0, 0, 400, 120);
    let mut buffer = Buffer::empty(area);
    let mut submit = |i: usize| {
        assert!(form.focus(channel));
        form.key(if i % 2 == 0 {
            KeyCode::Left
        } else {
            KeyCode::Right
        });
        assert_eq!(form.model().selected(channel), Some(9998 + i % 2));
        form.set(tags, "false");
        form.set(tags + 1, "false");
        assert!(form.validate().is_err());
        form.set(tags + (i % 2) as u64, "true");
        let (ticket, answers) = form.begin_submit().unwrap();
        out.clear();
        to_writer(&mut out, &answers).unwrap();
        std::hint::black_box(&out);
        buffer.reset();
        form.view().render(area, &mut buffer);
        std::hint::black_box(&buffer);
        assert!(form.finish_submit(&ticket, Ok(())));
    };
    for i in 0..10 {
        submit(i);
    }
    let start = snapshot();
    for i in 0..1000 {
        submit(i);
    }
    check_allocations(
        start,
        "JSON forms with 10k choices, invalid groups, serialization and accepted saves",
    );
}
