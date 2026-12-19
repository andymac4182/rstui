//! Measure complete draw calls for sparse, framed and dense changes.
//! ANSI mode includes encoding into the backend's reusable byte buffer.
use rstui_core::{Backend, Color, Position, Rect, Size, Style, Terminal, TestBackend};
use rstui_crossterm::CrosstermBackend;
use rstui_widgets::Block;
use std::{
    hint::black_box,
    io::{self, Write},
    time::Instant,
};

fn checkpoint(label: &str) {
    if std::env::var_os("RSTUI_BENCH_CPU").is_some() {
        println!("cpu {label}");
        io::stdout().flush().unwrap();
        io::stdin().read_line(&mut String::new()).unwrap();
    }
}
#[derive(Clone, Copy)]
enum Pattern {
    Field,
    Framed,
    Dense,
}
fn run<B: Backend>(backend: B, pattern: Pattern) {
    let mut terminal = Terminal::new(backend).unwrap();
    let mut draw = |i: u16| {
        let frame = terminal
            .draw(|frame| {
                let area = frame.area();
                match pattern {
                    Pattern::Field => (),
                    Pattern::Framed => {
                        frame.render_widget(Block::bordered().title_str(" Search "), area)
                    }
                    Pattern::Dense => {
                        frame
                            .buffer_mut()
                            .paint_region(area, '·', Style::new().fg(Color::Blue));
                    }
                }
                let y = area.height / 2;
                let label = if i % 2 == 0 { "#builds" } else { "#general" };
                frame.buffer_mut().set_str(
                    Position::new(3, y),
                    label,
                    Style::new().fg(Color::Cyan),
                );
                let x = 2 + i % area.width.saturating_sub(4);
                frame.buffer_mut().paint_region(
                    Rect::new(x, y + 1, 1, 1),
                    '▲',
                    Style::new().fg(Color::Yellow),
                );
            })
            .unwrap();
        black_box(frame.buffer);
    };
    for i in 0..8 {
        draw(i)
    }
    checkpoint("start");
    let start = Instant::now();
    for i in 0..1000 {
        draw(i)
    }
    let elapsed = start.elapsed();
    checkpoint("finish");
    println!("1000 frames in {elapsed:?}");
    black_box(terminal);
}

fn main() {
    let grid = std::env::var("RSTUI_BENCH_SIZE").unwrap_or_else(|_| "400x120".into());
    let (width, height) = grid.split_once('x').unwrap();
    let size = Size::new(width.parse().unwrap(), height.parse().unwrap());
    assert!(
        size.width >= 12
            && size.height >= 6
            && u32::from(size.width) * u32::from(size.height) <= 1_000_000
    );
    let mut args = std::env::args().skip(1);
    let pattern = match args.next().as_deref() {
        Some("field") | None => Pattern::Field,
        Some("frame") => Pattern::Framed,
        Some("dense") => Pattern::Dense,
        _ => panic!("expected field, frame or dense"),
    };
    if args.any(|a| a == "--ansi") {
        run(
            CrosstermBackend::new(io::sink()).with_fixed_size(size),
            pattern,
        );
    } else {
        run(TestBackend::new(size.width, size.height), pattern);
    }
}
