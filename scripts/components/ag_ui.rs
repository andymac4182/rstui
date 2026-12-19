fn ag_ui_updates() {
    use rstui_ai::ag_ui::{Framing, Limits, Session};
    let mut s = Session::with_limits(
        "t",
        Limits {
            replay: 16,
            ..Limits::default()
        },
    );
    let worker = s.start("r", Framing::Sse).unwrap();
    let start_run=b"data: {\"type\":\"RUN_STARTED\",\"threadId\":\"t\",\"runId\":\"r\"}\n\ndata: {\"type\":\"TEXT_MESSAGE_START\",\"messageId\":\"m\"}\n\n";
    s.feed(worker, start_run).unwrap();
    s.reserve_message("m", 1_000_000).unwrap();
    let records:Vec<_>=(0..64).map(|i|format!("id: {i:04}\ndata: {{\"type\":\"TEXT_MESSAGE_CONTENT\",\"messageId\":\"m\",\"delta\":\"A\\n\\\"é🌏\"}}\n\n")).collect();
    let mut draw = |i: usize| {
        let bytes = records[i % records.len()].as_bytes();
        for fragment in bytes.chunks(11) {
            s.feed(worker, fragment).unwrap();
        }
        std::hint::black_box(s.messages());
    };
    for i in 0..64 {
        draw(i);
    }
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(
        start,
        "pre-sized AG-UI string deltas, SSE fragments and bounded event ids",
    );
}
