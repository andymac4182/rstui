//! Repeated 400×120 chart, table and calendar renders, with optional counter checkpoints for
//! scripts/bench-cpu.py. Includes clearing, excludes terminal I/O and diff.
#[path = "chart_cpu/projection.rs"]
mod projection;

use rstui_core::{Buffer, Color, Rect, Style, Widget};
use rstui_widgets::{
    BandPoint, Bullet, BulletChart, BulletChartDirection, CalendarEvent, CellSource, CellValue,
    CheckState, Column, DayView, MonthView, PieChart, Pin, Plot, PlotLayer, PlotMark, PlotScale,
    Sankey, SankeyLink, SankeyNode, Slice, TableEditor, TableLayout, TableModel, VirtualTable,
    WeekView,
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
struct Events {
    labels: bool,
}
impl CellSource for Events {
    fn row_count(&self) -> usize {
        1_000_000
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        if self.labels || column == 0 {
            CellValue::Text("notification")
        } else {
            CellValue::Integer((column + row as u64) as i64)
        }
    }
}

// Use raw positions so the counters include pixel placement and layer
// composition without the trigonometry of generating a scene.
struct PixelLayer {
    width: usize,
    height: usize,
    phase: usize,
    step: usize,
}
impl rstui_widgets::canvas::Shape for PixelLayer {
    fn draw(&self, painter: &mut rstui_widgets::canvas::Painter) {
        let colors = [Color::Red, Color::Green, Color::Yellow, Color::Blue];
        for i in (self.phase..self.width * self.height).step_by(self.step) {
            let x = i % self.width;
            let y = i / self.width;
            painter.paint_pixel(x, 2 * y, colors[x % 4]);
            painter.paint_pixel(x, 2 * y + 1, colors[y % 4]);
        }
    }
}

// Match the two 400×120 additional-states fixtures, with 96,000
// independent scalar writes in raster order.
struct Raster {
    width: usize,
    height: usize,
}
impl rstui_widgets::canvas::Shape for Raster {
    fn draw(&self, painter: &mut rstui_widgets::canvas::Painter) {
        for y in 0..self.height {
            for x in 0..self.width {
                painter.paint_pixel(x, 2 * y, Color::Indexed(x as u8));
                painter.paint_pixel(x, 2 * y + 1, Color::Indexed(y as u8));
            }
        }
    }
}

struct PixelRows {
    width: usize,
    colors: Vec<Color>,
    batched: bool,
}
impl rstui_widgets::canvas::Shape for PixelRows {
    fn draw(&self, painter: &mut rstui_widgets::canvas::Painter) {
        for (y, row) in self.colors.chunks(self.width).enumerate() {
            if self.batched {
                painter.paint_row(0, y, row);
            } else {
                for (x, &color) in row.iter().enumerate() {
                    painter.paint_pixel(x, y, color);
                }
            }
        }
    }
}

fn main() {
    rstui_widgets::RenderCache::new().scope(run);
}

fn run() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "bullet".into());
    let size = std::env::var("RSTUI_BENCH_SIZE").unwrap_or_else(|_| "400x120".into());
    let (cols, rows) = size.split_once('x').expect("expected COLSxROWS");
    let area = Rect::new(0, 0, cols.parse().unwrap(), rows.parse().unwrap());
    assert!((1..=1_000_000).contains(&(usize::from(area.width) * usize::from(area.height))));
    if let Some(kind) = mode.strip_prefix("project-") {
        projection::run(kind, area);
        return;
    }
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
    let tiles = [48, 27, 15, 10, 7, 6, 4, 3]
        .map(|n| rstui_widgets::TreemapTile::new(n, Color::Indexed(n as u8), "region"));
    let end = if mode == "sparse_flow" { u16::MAX } else { 2 };
    let nodes = [
        SankeyNode::new(0, "visits"),
        SankeyNode::new(end / 2, "signup"),
        SankeyNode::new(end / 2, "bounce"),
        SankeyNode::new(end, "active"),
        SankeyNode::new(end, "churn"),
    ];
    let links = [
        SankeyLink::new(0, 1, 60),
        SankeyLink::new(0, 2, 40),
        SankeyLink::new(1, 3, 45),
        SankeyLink::new(1, 4, 15),
    ];
    let events = [
        CalendarEvent::new(1, "Standup")
            .with_day(0)
            .with_span(540, 570)
            .with_color(Color::Cyan),
        CalendarEvent::new(2, "Design review")
            .with_day(1)
            .with_span(600, 690)
            .with_color(Color::Green),
        CalendarEvent::new(3, "Check-in")
            .with_day(1)
            .with_span(660, 720)
            .with_color(Color::Magenta),
        CalendarEvent::new(4, "Planning")
            .with_day(3)
            .with_span(840, 900)
            .with_color(Color::Blue),
        CalendarEvent::new(5, "Offsite")
            .with_day(3)
            .with_end_day(4)
            .with_all_day(true)
            .with_color(Color::Yellow),
    ];
    let weekdays = ["Mon", "Tue", "Wed", "Thu", "Fri"];
    let crowded: Vec<_> = (0..1024)
        .map(|n| {
            CalendarEvent::new(n, "Rooms")
                .with_day(1)
                .with_span(540 + (n % 40) as u16, 720)
        })
        .collect();
    let long = "meeting ".repeat(160);
    let booked: Vec<_> = (0..512)
        .map(|i| {
            CalendarEvent::new(i, long.as_str())
                .with_day((i / 16) as i64)
                .with_span(540, 675)
                .with_location(long.as_str())
        })
        .collect();
    let trips: Vec<_> = (0..2048)
        .map(|i| {
            let day = (i % 39) as i64 - 4;
            CalendarEvent::new(i, long.as_str())
                .with_day(day)
                .with_end_day(day + (i % 8) as i64)
                .with_color(Color::Yellow)
        })
        .collect();
    let source = Events {
        labels: mode == "labels",
    };
    let mut model = TableModel::new(
        &source,
        (0..if mode == "narrow" { 1024 } else { 100 })
            .map(|id| Column::new(id, "Value", if mode == "narrow" { 2 } else { 10 })),
    )
    .unwrap();
    model.columns.pin(0, Pin::Start);
    model.select(&source, 400_002, 5, false);
    model.select(&source, 400_015, 12, true);
    let mut spans = TableLayout::default();
    spans.header(0, 0..3, "Pinned and scrolling").unwrap();
    spans.header(0, 3..100, "Counters").unwrap();
    spans.merge(400_002..400_005, 5..9).unwrap();
    spans.footer(0, 0..5, "Total").unwrap();
    let mut edit = TableEditor::default();
    let table = || {
        VirtualTable::new(&source, &model)
            .offsets(400_000, 35)
            .pinned_rows(1, 1)
    };
    let sheet = || table().layout(&spans).gutter(CheckState::Mixed);
    assert!(edit.begin(&sheet()));
    let samples: Vec<_> = (0..4096)
        .map(|i| {
            let x = f64::from(i);
            (x, 52. + 32. * (x * 0.012).sin() + 8. * (x * 0.047).cos())
        })
        .collect();
    let band: Vec<_> = samples
        .iter()
        .map(|&(x, y)| BandPoint::new(x, y - 7., y + 7.))
        .collect();
    let plot = Plot::new(PlotScale::linear(0., 4095.), PlotScale::linear(0., 100.));
    let area_layer = PlotLayer::new(PlotMark::Area(&samples, 0.), Style::new().fg(Color::Blue));
    let ribbon = PlotLayer::new(PlotMark::Band(&band), Style::new().fg(Color::Cyan));
    let overlay = [
        area_layer,
        ribbon,
        PlotLayer::new(PlotMark::Line(&samples), Style::new().fg(Color::White)),
        PlotLayer::new(PlotMark::RuleY(80.), Style::new().fg(Color::Red)),
        PlotLayer::new(PlotMark::RuleX(2300.), Style::new().fg(Color::Yellow)),
    ];
    use rstui_widgets::{
        FieldBand, FieldMode, PlotDot, PlotField, PlotMesh, PolarLayer, PolarMark, PolarPlot,
        SunNode, Sunburst,
    };
    let diagram = Plot::new(PlotScale::linear(0., 399.), PlotScale::linear(0., 119.)).axes(false);
    let mut mesh = PlotMesh::default();
    let mut field = PlotField::default();
    let mut tree = Sunburst::default();
    let unit = PlotScale::linear(0., 1.);
    let polar = PolarPlot::new(unit, unit).hole(0.12);
    let points = || {
        (0..8192).map(|i| {
            PlotDot::new(
                i,
                ((i * 337) % 400) as f64,
                ((i * 13 + i / 400 * 27) % 120) as f64,
                0,
            )
        })
    };
    if mode == "mesh" {
        mesh.prepare(diagram.layout(area), points());
        mesh.triangulate();
    }
    if mode == "bins" {
        field.hex_bins(diagram.layout(area), points().map(|p| (p.x, p.y)), 3);
        assert!(field.palette(
            &[
                FieldBand::new(1., '░', Style::new().fg(Color::Blue)),
                FieldBand::new(2., '▒', Style::new().fg(Color::Cyan)),
                FieldBand::new(3., '█', Style::new().fg(Color::Yellow))
            ],
            FieldMode::Filled
        ));
    }
    if mode == "sunburst" {
        let rows = (0..10_000).map(|i| {
            let depth = match (i % 2000, i % 100) {
                (0, _) => 0,
                (_, 1) => 1,
                _ => 2,
            };
            SunNode::new(
                i,
                depth,
                1,
                Style::new().fg(if i % 2 == 0 { Color::Blue } else { Color::Cyan }),
            )
        });
        tree.prepare(polar.layout(area), rows, None).unwrap();
    }
    let mesh_layers = [
        PlotLayer::new(PlotMark::Voronoi(&mesh), Style::new().fg(Color::Cyan)).symbol('·'),
        PlotLayer::new(PlotMark::Delaunay(&mesh), Style::new().fg(Color::Yellow)).symbol('•'),
    ];
    let fields = [PlotLayer::new(PlotMark::Field(&field), Style::new())];
    let hierarchy = [PolarLayer::new(
        PolarMark::Sunburst(&tree, None),
        Style::new(),
    )];
    // Per-screen workloads keep the sample and title arrays outside the frame.
    let signal: Vec<_> = (0..u64::from(area.width))
        .map(|i| i.wrapping_mul(1309) % 253)
        .collect();
    let titles: Vec<_> = (0..256)
        .map(|i| rstui_core::Line::raw(format!("Channel {i}")))
        .collect();
    let agenda = rstui_widgets::AgendaIndex::new(&booked);
    use rstui_widgets::{Dodge, DotLayout, PlotVector, RadarAxis, RadarChart, RadarSeries};
    let axes = [
        RadarAxis::new(100.0, "speed"),
        RadarAxis::new(100.0, "uptime"),
        RadarAxis::new(100.0, "scale"),
        RadarAxis::new(100.0, "cost"),
        RadarAxis::new(100.0, "docs"),
    ];
    let edge = [88.0, 99.0, 70.0, 60.0, 92.0];
    let core = [72.0, 95.0, 90.0, 80.0, 55.0];
    let series = [
        RadarSeries::new(&edge, Color::Cyan),
        RadarSeries::new(&core, Color::Magenta),
    ];

    let chart = Plot::new(PlotScale::linear(0., 1023.), PlotScale::linear(0., 255.)).axes(false);
    let mut cloud = DotLayout::default();
    if mode == "cloud" {
        cloud.prepare(
            chart.layout(area),
            (0..8192).map(|i| {
                PlotDot::new(
                    i,
                    ((i * 439) % 1024) as f64,
                    ((i * 57 + i / 1024 * 17) % 256) as f64,
                    (i % 3) as u16,
                )
            }),
            Dodge::Overlay,
        );
    }
    let vectors: Vec<_> = (0..128)
        .map(|i| PlotVector::offset((f64::from(i * 8), 32.), (6., 22.)))
        .collect();
    let density: Vec<_> = (0..1024)
        .map(|i| (f64::from(i), (f64::from(i) * 0.024).sin() + 1.))
        .collect();
    let layers = [
        PlotLayer::new(PlotMark::Ridge(&density, 110., 34.), Style::new()),
        PlotLayer::new(PlotMark::Dots(&cloud), Style::new()),
        PlotLayer::new(PlotMark::Arrows(&vectors), Style::new()),
    ];
    use rstui_widgets::{
        Bar, BarChart, BarChartDirection, Funnel, FunnelStage, Violin, ViolinChart,
        ViolinOrientation, Waterfall, WaterfallDirection, WaterfallStep,
        canvas::Marker,
        scatter_plot::{ScatterPlot, Series},
    };
    let bars = [
        Bar::new(128, "Mon"),
        Bar::new(97, "Tue"),
        Bar::new(72, "Wed"),
        Bar::new(54, "Thu"),
        Bar::new(111, "Fri"),
    ];
    let steps = [
        WaterfallStep::delta(4200, "Revenue"),
        WaterfallStep::delta(-1475, "Costs"),
        WaterfallStep::delta(890, "Other"),
        WaterfallStep::total("Net"),
    ];
    let stages = [
        FunnelStage::new(12_480, "Visitors"),
        FunnelStage::new(5_230, "Sign-ups"),
        FunnelStage::new(2_110, "Trials"),
        FunnelStage::new(640, "Paid"),
    ];
    use rstui_widgets::{StackMode, StackedBar, StackedBarChart};
    let stack = [
        ("API", 84, 23, 4),
        ("DB", 34, 15, 51),
        ("App", 51, 34, 41),
        ("Web", 12, 46, 13),
        ("Job", 26, 50, 3),
    ]
    .map(|(name, a, b, c)| {
        StackedBar::new(
            name,
            vec![(a, Color::Blue), (b, Color::Yellow), (c, Color::Green)],
        )
    });
    use rstui_widgets::{Histogram, HistogramBucket, Percentile};
    let buckets = [46, 63, 79, 88, 92, 67, 44, 39].map(|n| HistogramBucket::new(n, "ms"));
    let percentiles = [Percentile::new(0.5, "p50"), Percentile::new(0.9, "p90")];
    let cell_width = if mode == "heat_wide" { 8 } else { 1 };
    let columns = usize::from(area.width.div_ceil(cell_width));
    let values = if mode.starts_with("heat") {
        (0..columns * usize::from(area.height))
            .map(|i| {
                if mode == "heat_float" {
                    ((i * 1748 + 17) % 12609) as f64 / 127.8 - 20.5
                } else {
                    ((53 * i + 17) % 1000) as f64
                }
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let distribution = |mean: f64| {
        (0..64)
            .map(|i| {
                let x = (f64::from(i) - mean) / 10.;
                (-x * x * 0.5).exp()
            })
            .collect::<Vec<f64>>()
    };
    let violins = [
        Violin::new("api", distribution(22.)).median(22.),
        Violin::new("db", distribution(38.)).median(38.),
        Violin::new("web", distribution(15.)).median(15.),
    ];
    let points: Vec<_> = (0..128)
        .map(|i| (f64::from(i), f64::from(i * 43 % 107)))
        .collect();
    let scatter = [
        Series::new(&points[..96], Color::Green),
        Series::new(&points[96..], Color::Magenta).marker(Marker::HalfBlock),
    ];
    let image = PixelRows {
        width: usize::from(area.width),
        batched: mode == "rows",
        colors: (0..usize::from(area.width) * usize::from(area.height) * 2)
            .map(|i| Color::Rgb(i as u8, (i >> 4) as u8, (i >> 7) as u8))
            .collect(),
    };
    let raster = Raster {
        width: usize::from(area.width),
        height: usize::from(area.height),
    };
    let mut draw = || {
        buf.reset();
        match mode.as_str() {
            "background" | "paired" | "stripe" => {
                let mut style = Style::new().bg(Color::Indexed(42));
                if mode == "paired" {
                    style = style.fg(Color::Cyan);
                }
                if mode == "stripe" {
                    for x in (0..area.width).step_by(14) {
                        buf.set_style(
                            Rect::new(x, 0, (area.width - x).min(14), area.height),
                            black_box(style),
                        );
                    }
                } else {
                    buf.set_style(area, black_box(style));
                }
            }
            "mono_dense" | "mixed_dense" => {
                let canvas = rstui_widgets::canvas::Canvas::default();
                let canvas = if mode == "mono_dense" {
                    canvas.single_ink(Color::Blue)
                } else {
                    canvas.marker(Marker::HalfBlock)
                };
                canvas
                    .paint(|ctx| ctx.draw(black_box(&raster)))
                    .render(area, &mut buf);
            }
            "rows" | "pixels" => rstui_widgets::canvas::Canvas::default()
                .marker(Marker::HalfBlock)
                .paint(|ctx| ctx.draw(black_box(&image)))
                .render(area, &mut buf),
            "layered" | "solid" | "mono_layers" => {
                let sparse = mode != "solid";
                let canvas = rstui_widgets::canvas::Canvas::default();
                let canvas = if mode == "mono_layers" {
                    canvas.single_ink(Color::Blue)
                } else {
                    canvas.marker(Marker::HalfBlock)
                };
                canvas
                    .paint(|ctx| {
                        let mut layer = PixelLayer {
                            width: usize::from(area.width),
                            height: usize::from(area.height),
                            phase: 0,
                            step: if sparse { 191 } else { 1 },
                        };
                        for phase in 0..if sparse { 12 } else { 1 } {
                            if phase != 0 {
                                ctx.layer();
                            }
                            layer.phase = phase;
                            ctx.draw(black_box(&layer));
                        }
                    })
                    .render(area, &mut buf);
            }
            "bars" | "bars_h" => {
                let (dir, axis) = if mode == "bars" {
                    (BarChartDirection::Vertical, area.width)
                } else {
                    (BarChartDirection::Horizontal, area.height)
                };
                BarChart::from_slice(black_box(&bars))
                    .direction(dir)
                    .bar_width((axis / 5).saturating_sub(1).max(1))
                    .bar_style(Style::new().fg(Color::Blue))
                    .render(area, &mut buf);
            }
            "stacked" | "stacked_h" | "grouped" | "grouped_h" => {
                let (dir, axis) = if mode.ends_with("_h") {
                    (BarChartDirection::Horizontal, area.height)
                } else {
                    (BarChartDirection::Vertical, area.width)
                };
                let kind = if mode.starts_with("stacked") {
                    StackMode::Stacked
                } else {
                    StackMode::Grouped
                };
                StackedBarChart::from_slice(black_box(&stack))
                    .mode(kind)
                    .direction(dir)
                    .bar_width((axis / 5).saturating_sub(1).max(1))
                    .render(area, &mut buf);
            }
            "histogram" => Histogram::new(black_box(&buckets))
                .bar_width((area.width / 8).saturating_sub(1).max(1))
                .percentiles(&percentiles)
                .bar_style(Style::new().fg(Color::Blue))
                .render(area, &mut buf),
            "heat" | "heat_rgb" | "heat_float" | "heat_wide" => {
                rstui_widgets::Heatmap::new(black_box(&values), columns)
                    .cell_width(cell_width)
                    .glyph_ramp(mode == "heat")
                    .low_color(Color::Rgb(12, 45, 63))
                    .high_color(Color::Rgb(240, 51, 80))
                    .render(area, &mut buf)
            }
            "waterfall" | "waterfall_h" => Waterfall::from_slice(black_box(&steps))
                .direction(if mode == "waterfall" {
                    WaterfallDirection::Vertical
                } else {
                    WaterfallDirection::Horizontal
                })
                .rise_style(Style::new().fg(Color::Green))
                .fall_style(Style::new().fg(Color::Red))
                .total_style(Style::new().fg(Color::Blue))
                .render(area, &mut buf),
            "funnel" => Funnel::from_slice(black_box(&stages))
                .bar_style(Style::new().fg(Color::Cyan))
                .render(area, &mut buf),
            "violin" | "violin_h" => ViolinChart::from_slice(black_box(&violins))
                .orientation(if mode == "violin" {
                    ViolinOrientation::Vertical
                } else {
                    ViolinOrientation::Horizontal
                })
                .violin_style(Style::new().fg(Color::Green))
                .render(area, &mut buf),
            "scatter" => ScatterPlot::from_slice(black_box(&scatter))
                .style(Style::new().fg(Color::Gray))
                .render(area, &mut buf),
            "agenda" => black_box(&agenda).view().offset(300).render(area, &mut buf),
            "radar" => RadarChart::new(black_box(&axes), black_box(&series))
                .rings(4)
                .grid_style(Style::new().fg(Color::Indexed(240)))
                .render(area, &mut buf),
            "cloud" => chart.layers(black_box(&layers)).render(area, &mut buf),
            "spark" => {
                for y in 0..area.height {
                    rstui_widgets::Sparkline::new(black_box(&signal))
                        .render(Rect::new(0, y, area.width, 1), &mut buf);
                }
            }
            "stats" => {
                for y in (0..area.height).step_by(4) {
                    rstui_widgets::StatPanel::plain("29 ms", "Latency")
                        .sparkline(black_box(&signal))
                        .render(Rect::new(0, y, area.width, 4), &mut buf);
                }
            }
            "tabs" => {
                for y in 0..area.height {
                    rstui_widgets::Tabs::segmented(black_box(&titles), usize::from(y) % 256)
                        .render(Rect::new(0, y, area.width, 1), &mut buf);
                }
            }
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
            "treemap" => rstui_widgets::Treemap::from_slice(black_box(&tiles))
                .padding(1)
                .render(area, &mut buf),
            "sankey" | "sparse_flow" => Sankey::new(black_box(&nodes), black_box(&links))
                .node_width(2)
                .render(area, &mut buf),
            "week" => WeekView::new(0, 5)
                .events(black_box(&events))
                .day_labels(&weekdays)
                .hours(8, 18)
                .now(Some(810))
                .today(Some(2))
                .selected_event(Some(2))
                .grid_style(Style::new().fg(Color::DarkGray))
                .render(area, &mut buf),
            "day" => DayView::new(1)
                .events(black_box(&events))
                .day_label("Tuesday")
                .hours(8, 18)
                .now(Some(810))
                .selected_event(Some(2))
                .grid_style(Style::new().fg(Color::DarkGray))
                .render(area, &mut buf),
            "overlaps" => DayView::new(1)
                .events(black_box(&crowded))
                .hours(8, 18)
                .render(area, &mut buf),
            "bookings" => MonthView::new(2026, 2, 28, 4)
                .events(black_box(&booked))
                .render(area, &mut buf),
            "trips" => MonthView::new(2026, 5, 31, 5)
                .events(black_box(&trips))
                .render(area, &mut buf),
            "month" => MonthView::new(2026, 5, 31, 5)
                .first_day(0)
                .events(black_box(&events))
                .today(Some(3))
                .selected(Some(4))
                .render(area, &mut buf),
            "mesh" => diagram
                .layers(black_box(&mesh_layers))
                .render(area, &mut buf),
            "bins" => diagram.layers(black_box(&fields)).render(area, &mut buf),
            "sunburst" => polar.layers(black_box(&hierarchy)).render(area, &mut buf),
            "area" => plot.layers(black_box(&[area_layer])).render(area, &mut buf),
            "ribbon" => plot.layers(black_box(&[ribbon])).render(area, &mut buf),
            "overlay" => plot.layers(black_box(&overlay)).render(area, &mut buf),
            "table" | "narrow" | "labels" => black_box(table()).render(area, &mut buf),
            "sheet" => black_box(sheet().editor(&edit)).render(area, &mut buf),
            _ => panic!("unknown chart, table or calendar workload: {mode}"),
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
