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
    Wash,
    Flip,
    Stripe,
    Drawer,
    Popup,
    Event,
    Content,
    Shimmer,
    Loading,
    Ring,
    Modal,
    Help,
    Keymap,
    Paragraph,
    Labels,
    Wrapped,
    Log,
    Editor,
    Jump,
    Syntax,
    Code,
    A2ui,
    Manual,
    ManualWindow,
    Patch,
    PatchWindow,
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
    use rstui_code::{CodeBlock, CodeDocument, Editor, SyntaxStyles};
    use rstui_core::{KeyCode, KeyModifiers, TextArea};
    use rstui_kitchen_sink::{KitchenSink, Msg};
    use rstui_runtime::App;
    let editor = if matches!(pattern, Pattern::Jump) {
        TextArea::from_value("hidden text\n".repeat(10_000) + &paragraph)
    } else if matches!(pattern, Pattern::Editor | Pattern::Syntax) {
        TextArea::from_value(&paragraph)
    } else {
        TextArea::default()
    };
    let overlay: Vec<_> = if matches!(pattern, Pattern::Syntax) {
        (0..paragraph.len())
            .map(|i| Style::new().fg(Color::Indexed(((i / 12) % 16) as u8)))
            .collect()
    } else {
        Vec::new()
    };
    let code = matches!(pattern, Pattern::Code).then(|| {
        let row = "const TIMEOUT: u32 = 1_000; ".repeat((width + 32).div_ceil(28)) + "\n";
        CodeDocument::from_file("config.rs", row.repeat(height + 25))
    });
    let theme = SyntaxStyles {
        keyword: Style::new().fg(Color::Blue),
        number: Style::new().fg(Color::Cyan),
        ..Default::default()
    };
    let app = matches!(pattern, Pattern::A2ui).then(|| {
        let mut app = KitchenSink::new(Size::new(area.width, area.height));
        for key in ":a2ui".chars().map(KeyCode::Char).chain([KeyCode::Enter]) {
            let _ = app.update(Msg::Key(key, KeyModifiers::NONE));
        }
        app
    });
    let appointment = rstui_widgets::CalendarEvent::new(42, "Design review")
        .with_day(19)
        .with_span(14 * 60, 15 * 60 + 30)
        .with_color(Color::Magenta)
        .with_location("Studio B")
        .with_description("Review the onboarding flow and agree on a release date.");
    let parts = [
        rstui_widgets::Slice::new(48, Color::Cyan, "/"),
        rstui_widgets::Slice::new(27, Color::Magenta, "/home"),
        rstui_widgets::Slice::new(15, Color::Yellow, "/var"),
        rstui_widgets::Slice::new(10, Color::Green, "swap"),
    ];
    let manual = matches!(pattern,Pattern::Manual|Pattern::ManualWindow).then(||{
        let source=(0..10_000)
            .map(|id|format!("- **Task-{id:05}** Verify [build {id}](#build) and review `src/lib.rs` before release.\n"))
            .collect::<String>();
        rstui_widgets::Markdown::new(source).prepare(area.width)
    });
    let patch = matches!(pattern, Pattern::Patch | Pattern::PatchWindow).then(|| {
        let source = (0..2_500)
            .map(|id| {
                format!("@@ -{id},2 +{id},2 @@\n let n = {id};\n-let id = {id};\n+let id = n;\n")
            })
            .collect::<String>();
        rstui_code::Diff::new(source)
            .side_by_side()
            .prepare(area.width)
    });
    let window = rstui_core::RowCache::default();
    let mut draw = |i: u16| {
        let frame = terminal
            .draw(|frame| {
                let area = frame.area();
                match pattern {
                    // Documents scroll instead of painting a marker over
                    // the page. Both variants show exactly the same content.
                    Pattern::Manual
                    | Pattern::ManualWindow
                    | Pattern::Patch
                    | Pattern::PatchWindow => {
                        let tick = usize::from(i % 64);
                        let top = (tick + 1).min(63 - tick);
                        if let Some(doc) = &manual {
                            let view = doc.view(top);
                            if matches!(pattern, Pattern::ManualWindow) {
                                view.render_opaque(area, frame.buffer_mut(), &window);
                            } else {
                                frame.render_widget(view, area);
                            }
                        } else {
                            let view = patch.as_ref().unwrap().view(top);
                            if matches!(pattern, Pattern::PatchWindow) {
                                view.render_opaque(area, frame.buffer_mut(), &window);
                            } else {
                                frame.render_widget(view, area);
                            }
                        }
                        return;
                    }
                    Pattern::Field => (),
                    Pattern::Editor | Pattern::Jump | Pattern::Syntax => {
                        let offset = if matches!(pattern, Pattern::Jump) {
                            10_000
                        } else {
                            0
                        };
                        frame.render_widget(
                            Editor::new(black_box(&editor))
                                .focused(true)
                                .syntax(&overlay)
                                .scroll((offset, 0))
                                .focus_style(
                                    Style::new()
                                        .fg(Color::Cyan)
                                        .bg(Color::Black)
                                        .add_modifier(Modifier::BOLD),
                                ),
                            area,
                        );
                        return;
                    }
                    Pattern::Code => {
                        frame.render_widget(
                            CodeBlock::new(black_box(code.as_ref().unwrap()))
                                .file("config.rs")
                                .syntax(&theme)
                                .scroll(21, 27)
                                .focus(35..50),
                            area,
                        );
                        return;
                    }
                    Pattern::A2ui => {
                        black_box(app.as_ref().unwrap()).view(frame);
                        return;
                    }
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
                    Pattern::Wash | Pattern::Flip | Pattern::Stripe => {
                        let odd = i & 1 != 0;
                        let symbol = if odd && matches!(pattern, Pattern::Flip) {
                            '.'
                        } else {
                            '='
                        };
                        let ink = if odd && !matches!(pattern, Pattern::Flip) {
                            Color::Rgb(114, 128, 207)
                        } else {
                            Color::Rgb(160, 124, 210)
                        };
                        let style = Style::new().fg(ink).bg(Color::Indexed(235));
                        if matches!(pattern, Pattern::Stripe) {
                            for y in (0..area.height).step_by(4) {
                                frame.buffer_mut().paint_region(
                                    Rect::new(0, y, area.width, 1),
                                    symbol,
                                    style,
                                )
                            }
                        } else {
                            frame.buffer_mut().paint_region(area, symbol, style);
                        }
                    }
                    Pattern::Dense => {
                        frame
                            .buffer_mut()
                            .paint_region(area, '·', Style::new().fg(Color::Blue));
                    }
                    Pattern::Popup | Pattern::Event => {
                        let dialog = Modal::new()
                            .width(Constraint::Percentage(90))
                            .height(Constraint::Percentage(90))
                            .block(Block::bordered().title_str(" Event "));
                        let inner = dialog.inner(area);
                        frame.render_widget(dialog, area);
                        if matches!(pattern, Pattern::Event) {
                            let event = rstui_widgets::EventCard::new(&appointment)
                                .day_label("Mon 19 May")
                                .time_style(Style::new().fg(Color::Cyan));
                            frame.render_widget(event, inner);
                        }
                    }
                    Pattern::Shimmer => frame.render_widget(
                        rstui_widgets::Skeleton::new()
                            .tick(usize::from(i))
                            .style(Style::new().fg(Color::DarkGray))
                            .shimmer_style(Style::new().fg(Color::Cyan)),
                        area,
                    ),
                    Pattern::Loading => {
                        let top = Rect::new(0, 0, area.width, area.height / 2);
                        let bottom =
                            Rect::new(0, top.bottom(), area.width, area.height - top.height);
                        let frame_top = Block::bordered().title_str(" Members ");
                        let panel = frame_top.inner(top);
                        frame.render_widget(frame_top, top);
                        frame.render_widget(Block::bordered().title_str(" Channels "), bottom);
                        frame.render_widget(
                            rstui_widgets::ResourceView::new(
                                rstui_widgets::ResourcePhase::Loading,
                                "",
                            )
                            .detail("Checking team membership")
                            .tick(usize::from(i)),
                            panel,
                        );
                    }
                    Pattern::Ring => frame.render_widget(
                        rstui_widgets::PieChart::from_slice(&parts)
                            .donut(Some(0.5))
                            .block(Block::bordered().title_str(" Disk "))
                            .style(Style::new().bg(Color::Indexed(235))),
                        area,
                    ),
                    Pattern::Content => {
                        frame.render_widget(Block::bordered().title_str(" Summary "), area);
                        let body = Rect::new(2, 2, area.width - 4, area.height - 4);
                        frame.render_widget(
                            Paragraph::plain("Current build").style(Style::new().bg(Color::Blue)),
                            body,
                        );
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
        Some("wash") => Pattern::Wash,
        Some("flip") => Pattern::Flip,
        Some("stripe") => Pattern::Stripe,
        Some("ring") => Pattern::Ring,
        Some("shimmer") => Pattern::Shimmer,
        Some("loading") => Pattern::Loading,
        Some("popup") => Pattern::Popup,
        Some("event") => Pattern::Event,
        Some("content") => Pattern::Content,
        Some("drawer") => Pattern::Drawer,
        Some("modal") => Pattern::Modal,
        Some("keymap") => Pattern::Keymap,
        Some("help") => Pattern::Help,
        Some("paragraph") => Pattern::Paragraph,
        Some("labels") => Pattern::Labels,
        Some("wrapped") => Pattern::Wrapped,
        Some("log") => Pattern::Log,
        Some("editor") => Pattern::Editor,
        Some("jump") => Pattern::Jump,
        Some("syntax") => Pattern::Syntax,
        Some("code") => Pattern::Code,
        Some("a2ui") => Pattern::A2ui,
        Some("manual") => Pattern::Manual,
        Some("manual-window") => Pattern::ManualWindow,
        Some("patch") => Pattern::Patch,
        Some("patch-window") => Pattern::PatchWindow,
        Some("snapshot") => return snapshot(size),
        _ => panic!(
            "expected field, frame, dense, wash, flip, stripe, drawer, modal, popup, event, content, shimmer, loading, ring, keymap, help, paragraph, labels, wrapped, log, editor, jump, syntax, code, a2ui, manual, manual-window, patch, patch-window or snapshot"
        ),
    };
    if args.any(|a| a == "--ansi") {
        run(
            CrosstermBackend::new(io::sink())
                .with_fixed_size(size)
                .with_scroll_regions(matches!(
                    pattern,
                    Pattern::Manual | Pattern::ManualWindow | Pattern::Patch | Pattern::PatchWindow
                )),
            pattern,
        );
    } else {
        run(TestBackend::new(size.width, size.height), pattern);
    }
}
