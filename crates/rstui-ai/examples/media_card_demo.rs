//! Attachment progress, text alternatives and explicit playback controls.
use rstui_ai::{MediaCard, MediaTransfer};
use rstui_core::{Constraint, Layout, Terminal, TestBackend};
use rstui_widgets::Block;
use std::time::Duration;

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(63, 13)).unwrap();
    let audio = MediaCard::new("interview.ogg", "audio/ogg")
        .duration(Duration::from_secs(132))
        .playback(Duration::from_secs(53), true)
        .allow_open(true)
        .transcript("00:51  The ridge was still covered in snow.\n00:55  We waited for the sun.");
    let upload = MediaCard::new("ridgeline.png", "image/png")
        .bytes(1_000_000)
        .transfer(MediaTransfer::Uploading(620_000));
    let image = MediaCard::new("map.png", "image/png")
        .dimensions(1920, 1080)
        .bytes(102_400)
        .transcript("A trail runs east from the hut to the ridge.")
        .allow_open(true);
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Field notes ");
            let body = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            let [first, second, third] = Layout::vertical([
                Constraint::Length(5),
                Constraint::Length(3),
                Constraint::Min(0),
            ])
            .areas(body);
            frame.render_widget(audio, first);
            frame.render_widget(upload, second);
            frame.render_widget(image, third);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
