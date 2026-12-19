// End-to-end, uncached virtual history jumps. The prepared history is the
// caller's model. The measured region includes a new view at each offset.
fn indexed() {
    changing_data();
    large_inputs();
    use rstui_core::{Buffer, Rect, ScrollState, Widget};
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let turns = (0..12_000)
        .map(|i| rstui_ai::UiMessage {
            id: i.to_string(),
            role: rstui_ai::Role::Assistant,
            parts: vec![rstui_ai::UiPart::Text {
                text: format!("Reply **{i}**\n\n- ready\n- next\n- [open](here)"),
                state: rstui_ai::StreamState::Done,
            }],
            metadata: None,
        })
        .collect();
    let history = rstui_ai::Transcript::new(turns, area.width);
    assert!(history.content_len() > 65_535);
    let mut scroll = ScrollState::default();
    let before = snapshot();
    for i in 0..150 {
        scroll.set_offset((i * 7907) % (history.content_len() - 120));
        buf.reset();
        history.view(&scroll).render(area, &mut buf);
        std::hint::black_box(&buf);
    }
    check_allocations(before, "indexed transcript random jumps");

    let document = "# Notes\n\n[read](#notes) the **next** row\n\n".repeat(17_000);
    let prepared = rstui_widgets::Markdown::new(&document).prepare(area.width);
    assert!(prepared.line_count() > 65_535);
    let before = snapshot();
    for i in 0..150 {
        let row = (i * 7907) % (prepared.line_count() - 120);
        buf.reset();
        prepared.view(row).render(area, &mut buf);
        let section = prepared.heading_at(row).unwrap();
        assert_eq!(prepared.anchor(&section.id), Some(section.row));
        for region in prepared.link_regions(area, row) {
            assert_eq!(
                prepared.link_at(region.rect.position(), area, row),
                Some(region.index)
            );
        }
        std::hint::black_box(&buf);
    }
    check_allocations(before, "indexed document random jumps and hit testing");
}

// Model input remains borrowed. Charge even the projection and layout
// iterator to the frame. Oversized arrays exercise the scoped spill pools.
fn large_inputs() {
    use rstui_core::{Buffer, Color, Line, Rect, Widget};
    use rstui_widgets::*;
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut cache = RenderCache::new();
    let rows = (1..=256)
        .map(|i| Line::from(format!("Row {i}")))
        .collect::<Vec<_>>();
    let bars = vec![Bar::new(3, "x"); 256];
    let slices = vec![Slice::new(4, Color::Green, "part"); 256];
    let dots = vec![scatter_plot::Series::new(&[(0., 1.), (2., 3.)], Color::Red); 256];
    let lines = vec![Series::new("x", &[(0., 1.), (2., 3.)]); 256];
    let steps = vec![WaterfallStep::delta(4, "x"); 256];
    let stacks = vec![StackedBar::new("x", vec![(4, Color::Blue), (5, Color::Red)]); 256];
    let stats = vec![BoxStats::new("x", 0., 1., 2., 3., 4.); 256];
    let violins = vec![Violin::new("x", vec![0., 0.2, 0.6, 0.5]); 256];
    let tiles = (1..=256)
        .map(|i| TreemapTile::new(i, Color::Yellow, "x"))
        .collect::<Vec<_>>();
    let candles = vec![Candle::new(3., 4., 1., 2.); 256];
    let tasks = vec![GanttTask::new(2, 6, "x"); 256];
    let bullets = vec![Bullet::new(4, 5, vec![3, 6], "x"); 256];
    let stages = vec![FunnelStage::new(5, "x"); 256];
    let descriptions = vec![DescriptionRow::new("key", "a long value"); 256];
    let sections = vec![AccordionSection::new("details"); 256];
    let fields = vec![FormField::new("key", 1); 256];
    let nodes = (0..128)
        .map(|i| SankeyNode::new(i / 32, "x"))
        .collect::<Vec<_>>();
    let links = (0..96)
        .map(|i| SankeyLink::new(i, i + 32, 5))
        .collect::<Vec<_>>();
    macro_rules! paint {
        ($widget:expr) => {{
            buf.reset();
            let before = snapshot();
            $widget.render(area, &mut buf);
            std::hint::black_box(&buf);
            before
        }};
    }
    for frame in 0..10 {
        let start = snapshot();
        cache.scope(|| {
            macro_rules! verify {
                ($widget:expr) => {{
                    let before = paint!($widget);
                    if frame > 1 {
                        check_allocations(before, stringify!($widget));
                    }
                }};
            }
            verify!(BarChart::from_slice(&bars));
            verify!(PieChart::from_slice(&slices));
            verify!(ScatterPlot::from_slice(&dots));
            verify!(LineChart::new(&lines));
            verify!(Waterfall::from_slice(&steps));
            verify!(StackedBarChart::from_slice(&stacks));
            verify!(BoxPlot::from_slice(&stats));
            verify!(ViolinChart::from_slice(&violins));
            verify!(Treemap::from_slice(&tiles));
            verify!(Candlestick::from_slice(&candles));
            verify!(Gantt::from_slice(&tasks));
            verify!(BulletChart::from_slice(&bullets));
            verify!(Funnel::from_slice(&stages));
            verify!(Flow::from_slice(&rows));
            verify!(
                Select::from_slice(&rows)
                    .open(true)
                    .highlight(frame * 5)
                    .offset(frame * 5)
            );
            verify!(DescriptionList::from_slice(&descriptions));
            verify!(Accordion::from_slice(&sections));
            verify!(Form::from_slice(&fields));
            std::hint::black_box(Form::from_slice(&fields).controls(area).last());
            verify!(Sankey::new(&nodes, &links));
            verify!(Paragraph::plain("borrowed\ntext").wrap(Wrap { trim: true }));
        });
        if frame > 1 {
            check_allocations(start, "large borrowed inputs including scoped draw");
        }
    }
}

// Exercise projection on every frame. Rebuild the uncached result as a
// reference, so a stale image cannot satisfy the allocation test.
fn changing_data() {
    use rstui_core::{Buffer, Color, Constraint, Rect, Widget};
    use rstui_jsonui::tree::{ChartKind::*, ChartSeries, UiNode};
    use rstui_widgets::{Grid, RenderCache, Row, Table, TableColumnFit};
    let area = Rect::new(0, 0, 400, 120);
    let mut expected = Buffer::empty(area);
    let mut actual = Buffer::empty(area);
    let mut cache = RenderCache::new();
    for kind in [
        Line, Area, Scatter, Sparkline, Heatmap, Histogram, Bar, Pie, StackedBar,
    ] {
        let series = [Color::Red, Color::Cyan, Color::Blue]
            .into_iter()
            .enumerate()
            .map(|(k, color)| ChartSeries {
                name: format!("series {k}"),
                points: (0..128)
                    .map(|i| (i as f64, ((i + k) % 10) as f64))
                    .collect(),
                color,
                labels: (0..128).map(|i| format!("item {i:03}")).collect(),
            })
            .collect();
        let mut node = UiNode::Chart {
            kind,
            series,
            cols: 16,
            height: area.height,
        };
        for round in 0..10 {
            if let UiNode::Chart { series, .. } = &mut node {
                let row = &mut series[0];
                row.points
                    .resize(if round % 2 == 0 { 128 } else { 75 }, (124., 0.2));
                row.points[3].1 = 3.25 * round as f64;
                row.labels[3].replace_range(..1, if round % 2 == 0 { "x" } else { "y" });
                row.name
                    .replace_range(..1, if round % 2 == 0 { "x" } else { "y" });
                row.color = if round % 2 == 0 {
                    Color::Yellow
                } else {
                    Color::Magenta
                };
            }
            expected.reset();
            node.render_read_only(area, &mut expected);
            let start = snapshot();
            actual.reset();
            cache.scope(|| node.render_read_only(area, &mut actual));
            if round > 1 {
                check_allocations(start, "updating a JSON chart");
            }
            assert_eq!(
                actual.cells(),
                expected.cells(),
                "changing {kind:?}, frame {round}"
            );
        }
    }
    let widths = [Constraint::Fill(1); 100];
    let header = Row::new(["field"; 100]);
    let rows = vec![Row::new(["cell"; 100]); 180];
    let cells = [Constraint::Fill(2); 45];
    for frame in 0..10 {
        let start = snapshot();
        cache.scope(|| {
            let table = Table::borrowed(&rows, &widths)
                .header_ref(&header)
                .column_fit(TableColumnFit::Proportional)
                .offset(frame);
            let mut count = 0;
            table.for_each_column(area, |_, _| count += 1);
            assert_eq!(count, 100);
            std::hint::black_box(table.header_cell_at(area, area.position()));
            table.render(area, &mut actual);
            let grid = Grid::from_slices(&cells, &widths);
            let mut count = 0;
            grid.for_each_cell(area, |_, _, rect| {
                std::hint::black_box(rect);
                count += 1;
            });
            assert_eq!(count, 4500);
            std::hint::black_box(grid.cell(area, 20, 70));
        });
        if frame > 1 {
            check_allocations(start, "100-column grid, table, layout and hits");
        }
    }
}
