//! Measure complete draw calls for sparse, framed and dense changes.
//! ANSI mode includes encoding into the backend's reusable byte buffer.
use rstui_core::{
    Backend, Color, Constraint, Modifier, Position, Rect, Size, Style, Terminal, TestBackend,
};
use rstui_crossterm::CrosstermBackend;
use rstui_widgets::{
    Block, Drawer, HelpEntry, HelpOverlay, KeymapRow, KeymapView, Modal, Paragraph, Wrap,
};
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
    Drawer,
    Modal,
    Help,
    Keymap,
    Paragraph,
    Labels,
    Wrapped,
    Log,
}
fn run<B: Backend>(backend: B, pattern: Pattern) {
    let mut terminal = Terminal::new(backend).unwrap();
    let rows = [
        KeymapRow::new("Search", ["Ctrl", "K"]),
        KeymapRow::new("Help", ["?"]),
    ];
    let entries = [
        HelpEntry::new(["Ctrl", "K"], "Search"),
        HelpEntry::new(["?"], "Toggle help"),
    ];
    let area = terminal.area();
    let height = usize::from(area.height);
    let width = usize::from(area.width);
    const SAMPLE: &str = "build complete  release at 09.45  status ready  tests passed  ";
    let ascii = SAMPLE.repeat(width.div_ceil(SAMPLE.len()));
    let line = &ascii[..width];
    let paragraph = format!("{line}\n").repeat(height);
    let log = if matches!(pattern, Pattern::Log) {
        // Fixed test data. Jump across 10,000 indexed log lines before painting.
        (0..10_000 + height)
            .map(|_| rstui_core::Line::raw(line))
            .collect()
    } else {
        Vec::new()
    };
    let mut draw = |i: u16| {
        let frame = terminal
            .draw(|frame| {
                let area = frame.area();
                match pattern {
                    Pattern::Field => (),
                    Pattern::Paragraph => {
                        frame.render_widget(Paragraph::plain(black_box(&paragraph)), area)
                    }
                    Pattern::Log => frame.render_widget(
                        Paragraph::from_lines(black_box(&log)).scroll_rows(9000 + usize::from(i)),
                        area,
                    ),
                    Pattern::Labels => {
                        let style = Style::new().fg(Color::Cyan);
                        for y in 0..area.height {
                            frame
                                .buffer_mut()
                                .set_str(Position::new(0, y), black_box(line), style);
                        }
                    }
                    Pattern::Wrapped => Paragraph::render_wrapped(
                        black_box(&paragraph),
                        Wrap { trim: true },
                        Style::new(),
                        area,
                        frame.buffer_mut(),
                    ),
                    Pattern::Help | Pattern::Keymap => {
                        frame.render_widget(Block::bordered().title_str(" Workspace "), area);
                        let block = Block::bordered().title_str(" Shortcuts ");
                        let dim = Style::new().bg(Color::DarkGray);
                        let panel = Style::new().bg(Color::Blue).fg(Color::White);
                        if matches!(pattern, Pattern::Help) {
                            frame.render_widget(
                                HelpOverlay::new(&entries)
                                    .block(block)
                                    .style(panel)
                                    .width(Constraint::Percentage(60))
                                    .height(Constraint::Percentage(70))
                                    .backdrop_style(dim),
                                area,
                            );
                        } else {
                            frame.render_widget(
                                KeymapView::new(&rows)
                                    .block(block)
                                    .style(panel)
                                    .backdrop_style(dim),
                                area,
                            );
                        }
                    }
                    Pattern::Framed => {
                        frame.render_widget(Block::bordered().title_str(" Search "), area)
                    }
                    Pattern::Dense => {
                        frame
                            .buffer_mut()
                            .paint_region(area, '·', Style::new().fg(Color::Blue));
                    }
                    Pattern::Drawer | Pattern::Modal => {
                        frame.render_widget(Block::bordered().title_str(" Workspace "), area);
                        let block = Block::bordered()
                            .title_str(" Preferences ")
                            .style(Style::new().fg(Color::White));
                        let panel = Style::new().bg(Color::Blue);
                        match pattern {
                            Pattern::Drawer => frame.render_widget(
                                Drawer::new()
                                    .open(true)
                                    .size(Constraint::Percentage(35))
                                    .backdrop_style(Style::new().fg(Color::DarkGray))
                                    .style(panel)
                                    .block(block),
                                area,
                            ),
                            _ => frame.render_widget(
                                Modal::new()
                                    .width(Constraint::Percentage(60))
                                    .height(Constraint::Percentage(70))
                                    .backdrop_style(Style::new().add_modifier(Modifier::DIM))
                                    .style(panel)
                                    .block(block),
                                area,
                            ),
                        }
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

// Reuse the output string just as a headless app comparing frames can.
fn snapshot(size: Size) {
    use std::fmt::Write as _;
    let mut terminal = Terminal::new(TestBackend::new(size.width, size.height)).unwrap();
    terminal
        .draw(|frame| {
            frame.render_widget(Block::bordered().title_str(" Events "), frame.area());
            for y in 1..size.height - 1 {
                frame
                    .buffer_mut()
                    .set_str(Position::new(1, y), "café  Δ  ログ  🦀", Style::new());
            }
        })
        .unwrap();
    let backend = terminal.backend();
    let mut output = backend.to_string();
    checkpoint("start");
    let start = Instant::now();
    for _ in 0..1_000 {
        output.clear();
        write!(&mut output, "{}", black_box(backend)).unwrap();
        black_box(output.as_str());
    }
    let elapsed = start.elapsed();
    checkpoint("finish");
    println!("1000 frames in {elapsed:?}");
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
        Some("drawer") => Pattern::Drawer,
        Some("modal") => Pattern::Modal,
        Some("keymap") => Pattern::Keymap,
        Some("help") => Pattern::Help,
        Some("paragraph") => Pattern::Paragraph,
        Some("labels") => Pattern::Labels,
        Some("wrapped") => Pattern::Wrapped,
        Some("log") => Pattern::Log,
        Some("snapshot") => return snapshot(size),
        _ => panic!(
            "expected field, frame, dense, drawer, modal, keymap, help, paragraph, labels, wrapped, log or snapshot"
        ),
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
