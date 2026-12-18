//! Scroll the kitchen-sink Markdown screen with the rail and status bars.
//! Any key stops playback. Use --headless for an in-memory full-screen grid.

mod measurement;

use rstui_core::{Backend, KeyCode, KeyModifiers};
use rstui_kitchen_sink::{KitchenSink, Msg};
use rstui_runtime::{App, FRAME_BUDGET};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1);
    let period = match mode.as_deref() {
        None => Some(FRAME_BUDGET),
        Some("--unpaced") => Some(Duration::ZERO),
        Some("--headless" | "--check") => None,
        _ => return Err("expected --unpaced, --headless or --check".into()),
    };
    let size = if period.is_some() {
        rstui_crossterm::CrosstermBackend::new(std::io::stdout()).size()?
    } else {
        measurement::screen::size()
    };
    let mut app = KitchenSink::new(size);
    for key in [KeyCode::Char('7'), KeyCode::Right] {
        let _ = app.update(Msg::Key(key, KeyModifiers::NONE));
    }
    let report = measurement::run(
        app,
        period,
        |app, step| {
            // Reverse every 32 rows so the document never reaches the end.
            let key = if step % 64 < 32 {
                KeyCode::Down
            } else {
                KeyCode::Up
            };
            let _ = app.update(Msg::Key(key, KeyModifiers::NONE));
        },
        "Markdown · links + embedded diagrams",
        mode.as_deref() == Some("--check"),
    )?;
    println!(
        "{:.1} µs/frame including waits",
        report.seconds * 1e6 / f64::from(report.frames)
    );
    Ok(())
}
