//! A tail-following, bounded channel transcript.
use rstui_core::{Terminal, TestBackend};
use rstui_widgets::{Block, FeedHistory, MessageFeed, MessageRow};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(58, 13)).unwrap();
    let panel = Block::bordered().title_str(" # deployments   /   Live ");
    let area = panel.inner(terminal.area());
    let mut history = FeedHistory::new(512);
    for row in [
        MessageRow::LoadOlder("↑ Load older messages"),
        MessageRow::Day("Friday, 18 December"),
        MessageRow::Post {
            heading: "Mina    10:34",
            text: "The release candidate is ready for review.",
        },
        MessageRow::Post {
            heading: "Eli     10:35",
            text: "Checking the migration on the staging database now.",
        },
        MessageRow::Unread("────────  New messages  ────────"),
        MessageRow::Post {
            heading: "Deploy  10:38",
            text: "All 18 checks passed. Ready to promote.",
        },
        MessageRow::Post {
            heading: "Mina    10:40",
            text: "Thanks. I'll watch the rollout.",
        },
    ] {
        history.push(row);
    }
    history.prepare(area.width, area.height);
    terminal
        .draw(|frame| {
            frame.render_widget(panel, frame.area());
            frame.render_widget(MessageFeed::new(&history), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
