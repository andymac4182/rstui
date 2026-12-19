fn run_actions_updates() {
    use rstui_ai::{
        MediaAction, MediaCard, MediaTransfer, RunAction, RunEvent, RunState, RunStatus,
    };
    use rstui_core::{Buffer, Position, Rect, Widget};
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut run = RunState::default();
    let point = Position::new(399, 0);
    let lines = vec!["A prepared transcript."; 100_000];
    let audio = MediaCard::new("session.ogg", "audio/ogg")
        .transcript_lines(&lines, 99_880)
        .bytes(10_000);
    let mut cycle = |sent| {
        let id = run.start().unwrap();
        assert!(run.observe(id, RunEvent::Disconnected));
        let row = RunStatus::new(&run);
        row.render(area, &mut buf);
        let action = row.intent_at(point, area).unwrap();
        assert_eq!(action, RunAction::Reconnect);
        let new = run.apply(action).unwrap();
        assert!(!run.observe(id, RunEvent::Finished));
        assert!(run.observe(new, RunEvent::Streaming));
        assert_eq!(run.apply(RunAction::Stop), Some(new));
        let card = audio.transfer(MediaTransfer::Uploading(sent));
        card.render(area, &mut buf);
        assert_eq!(card.intent_at(point, area), Some(MediaAction::Cancel));
        std::hint::black_box(&buf);
    };
    cycle(0);
    let start = snapshot();
    for sent in (0..=10_000).step_by(10) {
        cycle(sent);
    }
    check_allocations(
        start,
        "1,001 worker replacements, attachment updates and deep transcript paints",
    );
}
