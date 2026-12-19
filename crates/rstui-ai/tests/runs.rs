//! Worker replacement, explicit user consent and tiny viewports.
use rstui_ai::*;
use rstui_core::{Buffer, Color, Position, Rect, RequestId, Style, Widget};
use std::time::Duration;

#[test]
fn cancelled_retried_and_reconnected_workers_cannot_replace_the_current_turn() {
    let mut run = RunState::default();
    assert_eq!(run.chat_status(), ChatStatus::Ready);
    assert!(run.apply(RunAction::Stop).is_none());
    let first = run.start().unwrap();
    assert_eq!(run.chat_status(), ChatStatus::Submitted);
    assert!(!run.observe(RequestId::next(), RunEvent::Finished));
    assert!(run.start().is_none());
    assert!(run.observe(first, RunEvent::Streaming));
    assert_eq!(run.chat_status(), ChatStatus::Streaming);
    assert!(run.observe(first, RunEvent::Waiting));
    assert_eq!(run.phase(), RunPhase::Waiting);
    assert!(run.observe(first, RunEvent::Disconnected));
    assert!(run.current().is_none());
    assert!(!run.observe(first, RunEvent::Finished));
    let second = run.apply(RunAction::Reconnect).unwrap();
    assert_ne!(first, second);
    assert!(!run.observe(first, RunEvent::Failed));
    assert!(run.observe(second, RunEvent::Paused));
    assert!(run.start().is_none());
    assert!(run.apply(RunAction::Retry).is_none());
    let third = run.apply(RunAction::Resume).unwrap();
    assert!(!run.observe(second, RunEvent::Finished));
    assert_eq!(run.apply(RunAction::Stop), Some(third));
    assert!(run.apply(RunAction::Stop).is_none());
    assert!(!run.observe(third, RunEvent::Streaming));
    let fourth = run.apply(RunAction::Retry).unwrap();
    assert!(run.observe(fourth, RunEvent::Failed));
    assert_eq!(run.chat_status(), ChatStatus::Error);
    let fifth = run.apply(RunAction::Retry).unwrap();
    assert!(run.observe(fifth, RunEvent::Finished));
    assert_eq!(run.attempts(), 5);
    assert!(run.apply(RunAction::Retry).is_none());
    let last = run.start().unwrap();
    assert_eq!(run.attempts(), 1);
    assert!(!run.observe(fifth, RunEvent::Paused));
    assert!(run.observe(last, RunEvent::Disconnected));
    assert_eq!(run.apply(RunAction::Stop), Some(last));
}

fn row(buf: &Buffer, row: Rect) -> String {
    (row.x..row.right())
        .map(|x| buf.get(Position::new(x, row.y)).unwrap().symbol)
        .collect()
}

#[test]
fn narrow_buttons_never_accept_an_invisible_action() {
    let mut run = RunState::default();
    let ticket = run.start().unwrap();
    run.observe(ticket, RunEvent::Disconnected);
    let long = "δ".repeat(70_000);
    let card = MediaCard::new(&long, "Video/Mp4")
        .allow_open(true)
        .playback(Duration::ZERO, false);
    let status = RunStatus::new(&run).detail(&long).usage(TokenUsage {
        input_tokens: Some(u64::MAX),
        output_tokens: Some(9),
        ..Default::default()
    });
    for width in 0..98 {
        for height in 0..5 {
            let area = Rect::new(3, 1, width, height);
            let mut a = Buffer::empty(Rect::new(0, 0, 105, 6));
            let mut b = a.clone();
            status.render(area, &mut a);
            card.render(area, &mut b);
            let r = row(&a, area);
            let c = row(&b, area);
            let hit = |s: &str, label: &str, p: Position| {
                let Some((prefix, _)) = s.split_once(label) else {
                    return false;
                };
                let x = area.x + prefix.chars().count() as u16;
                Rect::new(x, area.y, label.len() as u16, 1).contains(p)
            };
            for x in 0..=area.right() {
                for y in 0..=area.bottom() {
                    let p = Position::new(x, y);
                    let expected = hit(&r, "[ Reconnect ]", p)
                        .then_some(RunAction::Reconnect)
                        .or_else(|| hit(&r, "[ Stop ]", p).then_some(RunAction::Stop));
                    assert_eq!(status.intent_at(p, area), expected);
                    let expected = hit(&c, "[ Play ]", p)
                        .then_some(MediaAction::Play)
                        .or_else(|| hit(&c, "[ Open ]", p).then_some(MediaAction::Open));
                    assert_eq!(card.intent_at(p, area), expected);
                    if !area.contains(p) {
                        assert_eq!(a.get(p).unwrap(), &Default::default());
                        assert_eq!(b.get(p).unwrap(), &Default::default());
                    }
                }
            }
        }
    }
}

#[test]
fn metadata_only_is_inert_and_transfer_actions_displace_playback() {
    let clip =
        MediaCard::new("Intro", " AUDIO/ogg; codecs=opus ").duration(Duration::from_secs(15));
    assert_eq!(clip.actions(), [None, None]);
    assert!(clip.progress().is_none());
    let player = clip
        .playback(Duration::from_secs(20), true)
        .allow_open(true);
    assert_eq!(player.progress(), Some(1.0));
    assert_eq!(
        player.actions(),
        [Some(MediaAction::Pause), Some(MediaAction::Open)]
    );
    let upload = player.transfer(MediaTransfer::Uploading(u64::MAX));
    assert_eq!(upload.actions(), [Some(MediaAction::Cancel), None]);
    assert!(upload.progress().is_none());
    assert!(upload.bytes(0).progress().is_none());
    assert_eq!(upload.bytes(3).progress(), Some(1.0));
    assert_eq!(
        upload
            .transfer(MediaTransfer::Downloading(4))
            .bytes(8)
            .progress(),
        Some(0.5)
    );
    assert_eq!(
        upload.transfer(MediaTransfer::Failed("offline")).actions(),
        [Some(MediaAction::Retry), None]
    );
    assert!(player.duration(Duration::ZERO).progress().is_none());
    assert_eq!(
        MediaCard::new("PDF", "application/pdf")
            .playback(Duration::ZERO, true)
            .actions(),
        [None, None]
    );
    assert_eq!(MediaKind::from_mime("audio"), MediaKind::File);
}

#[test]
fn transcript_offset_is_independent_of_transfer_state() {
    let area = Rect::new(8, 2, 37, 5);
    let mut buf = Buffer::empty(area);
    let mut lines = vec!["the past"; 100_000];
    lines.extend(["First", "第二", "last"]);
    let card = MediaCard::new("draft.wav", "audio/wav").style(Style::new().fg(Color::Cyan));
    card.transcript_lines(&lines, 100_000)
        .render(area, &mut buf);
    assert_eq!(row(&buf, Rect::new(8, 4, 37, 1)).trim(), "First");
    let mut reference = Buffer::empty(area);
    card.transcript("First\r\n第二\nlast")
        .render(area, &mut reference);
    assert_eq!(buf, reference);
    let mut missing = Buffer::empty(area);
    card.transcript_lines(&lines, usize::MAX)
        .render(area, &mut missing);
    assert!(row(&missing, Rect::new(8, 4, 37, 1)).trim().is_empty());
}
