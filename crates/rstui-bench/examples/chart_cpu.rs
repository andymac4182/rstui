//! Repeated 400×120 chart renders, with optional counter checkpoints for
//! scripts/bench-cpu.py. Includes clearing, excludes terminal I/O and diff.
use rstui_core::{Buffer, Color, Rect, Style, Widget};
use rstui_widgets::{
    Bullet, BulletChart, BulletChartDirection, PieChart, Sankey, SankeyLink, SankeyNode, Slice,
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
fn main() {
    rstui_widgets::RenderCache::new().scope(run);
}

fn run() {
    let size = std::env::var("RSTUI_BENCH_SIZE").unwrap_or_else(|_| "400x120".into());
    let (cols, rows) = size.split_once('x').expect("expected COLSxROWS");
    let area = Rect::new(0, 0, cols.parse().unwrap(), rows.parse().unwrap());
    assert!((1..=1_000_000).contains(&(usize::from(area.width) * usize::from(area.height))));
    let mut buf = Buffer::empty(area);
    let kpis = [
        Bullet::new(78, 85, vec![50, 75, 100], "Revenue"),
        Bullet::new(91, 80, vec![60, 80, 100], "SLA %"),
        Bullet::new(42, 60, vec![40, 70, 100], "p99 ms"),
    ];
    let slices = [
        Slice::new(48, Color::Cyan, "/"),
        Slice::new(27, Color::Magenta, "/home"),
        Slice::new(15, Color::Yellow, "/var"),
        Slice::new(10, Color::Green, "swap"),
    ];
    let nodes = [
        SankeyNode::new(0, "visits"),
        SankeyNode::new(1, "signup"),
        SankeyNode::new(1, "bounce"),
        SankeyNode::new(2, "active"),
        SankeyNode::new(2, "churn"),
    ];
    let links = [
        SankeyLink::new(0, 1, 60),
        SankeyLink::new(0, 2, 40),
        SankeyLink::new(1, 3, 45),
        SankeyLink::new(1, 4, 15),
    ];
    let mode = std::env::args().nth(1).unwrap_or_else(|| "bullet".into());
    let mut draw = || {
        buf.reset();
        match mode.as_str() {
            "bullet" | "vertical" => BulletChart::from_slice(black_box(&kpis))
                .direction(if mode == "vertical" {
                    BulletChartDirection::Vertical
                } else {
                    BulletChartDirection::Horizontal
                })
                .max(Some(100))
                .bar_style(Style::new().fg(Color::Cyan))
                .target_style(Style::new().fg(Color::Red))
                .render(area, &mut buf),
            "pie" | "donut" => PieChart::from_slice(black_box(&slices))
                .donut((mode == "donut").then_some(0.5))
                .render(area, &mut buf),
            "sankey" => Sankey::new(black_box(&nodes), black_box(&links))
                .node_width(2)
                .render(area, &mut buf),
            _ => panic!("expected bullet, vertical, pie, donut or sankey"),
        }
        black_box(&buf);
    };
    for _ in 0..8 {
        draw();
    }
    checkpoint("start");
    let start = Instant::now();
    for _ in 0..1000 {
        draw();
    }
    let elapsed = start.elapsed();
    checkpoint("finish");
    println!("1000 frames in {elapsed:?}");
}
