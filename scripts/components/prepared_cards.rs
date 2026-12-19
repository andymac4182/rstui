fn prepared_cards_updates() {
    use rstui_ai::{
        Role, StreamState, ToolDocument, ToolState, ToolUiPart, Transcript, UiMessage, UiPart,
    };
    use rstui_core::{Buffer, Rect, ScrollState, Widget};
    use rstui_widgets::Markdown;
    let area = Rect::new(0, 0, 400, 120);
    let mut screen = Buffer::empty(area);
    let text = "### Results\n\n**Two** tasks completed\n\n- size\n- elapsed\n\n".repeat(200);
    let markdown = Markdown::new(text.as_str()).prepare(area.width);
    let tool = ToolDocument::from_owned(
        ToolUiPart {
            tool_name: "bench".to_owned(),
            tool_call_id: "492".to_owned(),
            state: ToolState::OutputAvailable,
            input: None,
            output: Some(text.into()),
            error_text: None,
        },
        area.width,
    );
    assert!(tool.max_scroll(area) > 100);
    let messages = (0..2_000)
        .map(|i| UiMessage {
            id: i.to_string(),
            role: Role::Assistant,
            parts: vec![UiPart::Text {
                text: "**Summary**\n\nReady for review.".into(),
                state: StreamState::Done,
            }],
            metadata: None,
        })
        .collect::<Vec<_>>();
    let history = Transcript::new(messages, area.width);
    let mut scroll = ScrollState::new();
    let mut draw = |i: usize| {
        scroll.set_offset(i * 50);
        screen.reset();
        history.view(&scroll).render(area, &mut screen);
        std::hint::black_box(&screen);
        screen.reset();
        let turn = history.message(1999 - i).unwrap();
        assert!(turn.height(area.width) > 1);
        turn.render(area, &mut screen);
        std::hint::black_box(&screen);
        screen.reset();
        markdown.view(i * 4).render(area, &mut screen);
        std::hint::black_box(&screen);
        screen.reset();
        tool.view()
            .open(true)
            .scroll_rows(i * 3)
            .render(area, &mut screen);
        std::hint::black_box(&screen);
    };
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(
        start,
        "first draw and scroll of a prepared transcript, message, Markdown and tool body",
    );
}
