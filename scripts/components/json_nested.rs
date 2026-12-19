fn json_nested_updates() {
    use rstui::{
        JsonForm,
        data::json::{json, to_writer},
    };
    use rstui_core::{Buffer, Rect, Widget};

    let key = "a/~".repeat(90);
    let path = format!("/email/{}", "a~1~0".repeat(90));
    let schema = json!({"type":"object","properties":{
        "email":{"type":"object","properties":{
            (key.as_str()):{"type":"number","default":12.5},
            "delivery":{"type":"object","properties":{
                "digest":{"type":"boolean","default":false},
                "tags":{"type":"array","items":{"enum":["ops","docs"]},"minItems":1,"default":["ops"]}
            },"required":["tags"]}
        },"required":["delivery"]}
    }});
    let mut form = JsonForm::new(&schema).unwrap();
    let toggle = form.presence("/email").unwrap();
    let value = form.fields_at(&path).unwrap().start;
    let tags = form.fields_at("/email/delivery/tags").unwrap().start;
    let mut output = Vec::with_capacity(1024);
    let rect = Rect::new(0, 0, 400, 120);
    let mut buffer = Buffer::empty(rect);
    let mut draw = |i: usize| {
        let on = i % 2 == 0;
        assert_eq!(form.fields_at(&path).unwrap().start, value);
        form.set(toggle, if on { "true" } else { "false" });
        if on {
            assert!(form.focus(tags));
            form.set(tags, "false");
            form.set(tags + 1, "false");
            assert!(form.validate().is_err());
            form.set(tags + (i / 2 % 2) as u64, "true");
        }
        assert_eq!(form.model().active(value), on);
        let (ticket, answers) = form.begin_submit().unwrap();
        output.clear();
        to_writer(&mut output, &answers).unwrap();
        assert_eq!(output.len() > 2, on);
        assert!(form.finish_submit(&ticket, Ok(())));
        buffer.reset();
        form.view().render(rect, &mut buffer);
        std::hint::black_box(&buffer);
    };
    for i in 0..8 {
        draw(i);
    }
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(
        start,
        "nested forms, long escaped paths, validation and answer serialization",
    );
}
