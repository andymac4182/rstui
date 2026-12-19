//! Live requests, interruption, recovery and retry in one status row per run.
use rstui_ai::{RunEvent, RunState, RunStatus, TokenUsage};
use rstui_core::{Rect, Terminal, TestBackend};
use rstui_widgets::Block;
use std::time::Duration;

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(63, 9)).unwrap();
    let runs = [
        RunEvent::Streaming,
        RunEvent::Waiting,
        RunEvent::Disconnected,
        RunEvent::Paused,
        RunEvent::Failed,
        RunEvent::Finished,
    ]
    .map(|event| {
        let mut run = RunState::default();
        let id = run.start().unwrap();
        run.observe(id, event);
        run
    });
    let details = [
        "Summary",
        "Review build",
        "Network lost",
        "Saved state",
        "Model busy",
        "Notes saved",
    ];
    let usage = TokenUsage {
        input_tokens: Some(410),
        output_tokens: Some(58),
        ..TokenUsage::default()
    };
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Assistant runs ");
            let body = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            for (i, (run, detail)) in runs
                .iter()
                .zip(details)
                .enumerate()
                .take(usize::from(body.height))
            {
                let row = Rect::new(body.x, body.y + i as u16, body.width, 1);
                let status = RunStatus::new(run)
                    .detail(detail)
                    .elapsed(Duration::from_secs(12 + i as u64));
                frame.render_widget(
                    if i == 0 || i == 5 {
                        status.usage(usage)
                    } else {
                        status
                    },
                    row,
                );
            }
        })
        .unwrap();
    print!("{}", terminal.backend());
}
