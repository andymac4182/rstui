# Charts & visualization

Charts draw caller-owned data into the terminal buffer. Use a
[`Plot`](#plot) to layer marks on shared axes. The specialized charts
below cover common dashboards, distributions and flows. Many provide
`hit_test` with the same geometry used for drawing. Pass the outer area
of the chart and the terminal pointer position.

[Back to the component library](README.md).

The flagship composition is the `dashboard` example —
`cargo run -p rstui-widgets --example dashboard` — which arranges KPI
bullets, a revenue trend, channel mix, a funnel, an ARR bridge, a roadmap
Gantt and an activity calendar in one screen.

---

## Canvas

![Canvas demo](media/canvas_demo.gif)

Use `Canvas` to draw points, lines, shapes and labels in data coordinates.
The marker determines how many pixels fit in a terminal cell.

- **Companion types:** `Marker` (`Braille`/`HalfBlock`/`Dot`/`Block`),
  `Points`, `CanvasLine`, `Rectangle`, `Shape` (the draw trait), `Context`,
  `Painter`
- **State model:** pure projection — the `paint(|ctx| …)` closure *reads*
  caller-owned data and draws it each frame (immediate mode, no retained
  scene); `Context::layer`/`print` add layers and data-space labels.

```rust
Canvas::default()
.x_bounds([f64; 2]) .y_bounds([f64; 2]) .marker(Marker)
.background(Style) .block(Block)
.pixels(&mut CanvasPixels) .single_ink(Color)
.paint(impl FnOnce(&mut Context))   // ctx.draw(&Points/&CanvasLine/&Rectangle), ctx.print, ctx.layer
```

For a two-color plot, choose `Marker::HalfBlock`. Each cell can hold an
upper and a lower color. Within a layer, the last write to each half wins.
When both halves have the same color, the result is a full block. Calling
`ctx.layer()` starts fresh coverage over the previous result.

Use `.single_ink(color)` for a half-block plot whose shapes all share one
color. This overrides individual shape colors and only needs two bits per
visible cell. Labels keep their own styles. Calling `.marker(...)` afterwards
restores individual shape colors.

For mixed colors, reserve storage once with
`CanvasPixels::with_capacity(400 * 120)` for a 400×120 screen. Pass
`.pixels(&mut pixels)` on each draw. Larger visible areas may grow the
vectors. This controls pixel storage only.

Without explicit pixel storage, mixed colors use inline storage for
up to 1,024 cells and the active [RenderCache](../component-performance.md)
above that. Without either cache, the renderer can hold 48,000 mixed
cells on the stack. The largest tier reserves 384,000 bytes for colors
and 12,000 bytes for coverage. Prefer `.pixels(&mut pixels)` on threads
with small stacks. Larger surfaces or a large canvas inside another
uncached canvas callback can allocate. Single-ink plots need only the
coverage mask.

A custom `Shape` can send entire rows with `Painter::paint_row`. The
coordinates count pixels from the top left of the plot. At half-block
resolution, rows zero and one occupy the first terminal row.

```rust
use rstui_core::Color;
use rstui_widgets::canvas::{Painter, Shape};

struct Strip<'a>(&'a [Color], &'a [Color]);

impl Shape for Strip<'_> {
    fn draw(&self, painter: &mut Painter) {
        painter.paint_row(0, 0, self.0);
        painter.paint_row(0, 1, self.1);
    }
}
```

Use `ctx.print_str(x, y, &text)` for plain labels, `ctx.print_line(x, y, &line)`
for prebuilt styled lines, or `ctx.print_runs(x, y, runs)` for borrowed
`(&str, Style)` pairs. The text may be local to the paint closure. Later
labels can add styles to earlier labels at the same position. Every
label draws above the last layer.

The first 16 visible runs and 256 bytes fit inline. For larger labels,
use a [RenderCache](../component-performance.md). Reserve room for the
largest visible set by warming a representative frame.

**Demo:** `cargo run -p rstui-widgets --example canvas_demo`

---

## ScatterPlot

![ScatterPlot demo](media/scatter_plot_demo.gif)

An X/Y point cloud inside framed, auto-fitting axes — the correlation panel.

- **Companion types:** `scatter_plot::Series` (kept module-qualified — too
  generic for the crate root), `Marker` (reused from [Canvas](#canvas))
- **State model:** pure projection of caller-owned `&[(f64, f64)]` point
  slices (one per `Series`); axis bounds auto-fit or are caller-set.

```rust
ScatterPlot::new(impl IntoIterator<Item = Series>)   // Series::new(&[(f64,f64)], Color).marker(Marker)
.x_bounds(Option<[f64; 2]>) .y_bounds(Option<[f64; 2]>)
.block(Block) .style(Style)
ScatterPlot::from_slice(&[Series])
.render_series(area: Rect, &mut Buffer, impl Iterator<Item = Series<'a>> + Clone)
```

**Demo:** `cargo run -p rstui-widgets --example scatter_plot_demo`

---

## PieChart

![PieChart demo](media/pie_chart_demo.gif)

A proportional disc (or donut) of coloured wedges with an optional legend.

- **Companion types:** `Slice`
- **State model:** pure projection of caller-owned `Slice` values (each a
  `value: u64` + `Color` + label); proportions are the widget's to compute.

```rust
PieChart::new(impl IntoIterator<Item = Slice>)        // Slice::new(u64, Color, impl Into<Line>)
.donut(Option<f64>) .legend(bool) .block(Block) .style(Style)
PieChart::from_slice(&[Slice])
.hit_test(area, position) -> Option<usize>
```

Use the same area for rendering and hit testing. A wedge and its
legend row return the same input index. Zero-weight slices can still
be chosen in the legend when the total is positive. Clicks in the donut
hole, corners, unused legend rows and borders return `None`.

**Demo:** `cargo run -p rstui-widgets --example pie_chart_demo`

---

## RadarChart

![RadarChart demo](media/radar_chart_demo.gif)

A spider/radar plot: N axes radiating from a shared centre with one or more
series polygons over concentric rings.

- **Companion types:** `RadarAxis`, `RadarSeries`
- **State model:** pure projection of caller-owned per-axis `&[f64]` series
  (`RadarSeries`) against caller-owned axis maxima (`RadarAxis`).

```rust
RadarChart::new(&[RadarAxis], &[RadarSeries])         // RadarAxis::new(max,label); RadarSeries::new(&[f64],Color)
.rings(u16) .block(Block) .style(Style) .grid_style(Style)
```

**Demo:** `cargo run -p rstui-widgets --example radar_chart_demo`

---

## BoxPlot

![BoxPlot demo](media/box_plot_demo.gif)

A box-and-whisker plot over a shared value scale — the distribution panel.

- **Companion types:** `BoxStats`, `BoxPlotOrientation` (`Horizontal`/`Vertical`)
- **State model:** pure projection of caller-owned five-number summaries
  (`BoxStats`: min/q1/median/q3/max + outliers); no statistics computed.

```rust
BoxPlot::new(impl IntoIterator<Item = BoxStats>)      // BoxStats::new(label,min,q1,median,q3,max).outliers(Vec<f64>)
.bounds(Option<[f64; 2]>) .orientation(BoxPlotOrientation) .block(Block)
.style(Style) .box_style(Style) .whisker_style(Style) .median_style(Style) .outlier_style(Style)
BoxPlot::from_slice(&[BoxStats])
```

**Demo:** `cargo run -p rstui-widgets --example box_plot_demo`

---

## ViolinChart

![ViolinChart demo](media/violin_chart_demo.gif)

A violin (density) plot over a shared value scale — the distribution-*shape*
sibling of [BoxPlot](#boxplot), which shows only the five-number summary.

- **Companion types:** `Violin`, `ViolinOrientation` (`Horizontal`/`Vertical`)
- **State model:** pure projection of a caller-computed density profile per
  `Violin` (`Vec<f64>` sampled across the window, like `BoxPlot` takes the
  precomputed quartiles — no statistics in the dependency-free widget) plus an
  optional median; symmetric body at eighth-block sub-cell thickness.

```rust
ViolinChart::new(impl IntoIterator<Item = Violin>)   // Violin::new(label, Vec<f64>).median(f64)
.bounds(Option<[f64; 2]>) .orientation(ViolinOrientation) .block(Block)
.style(Style) .violin_style(Style) .median_style(Style) .label_style(Style)
ViolinChart::from_slice(&[Violin])
```

**Demo:** `cargo run -p rstui-widgets --example violin_chart_demo`

---

## Candlestick

![Candlestick demo](media/candlestick_demo.gif)

An OHLC financial chart with eighth-block sub-cell bodies and a price axis.

- **Companion types:** `Candle`
- **State model:** pure projection of a caller-owned `&[Candle]`
  (open/high/low/close `f64`); bullish/bearish colouring is derived.

```rust
Candlestick::new(impl IntoIterator<Item = Candle>)    // Candle::new(open,high,low,close)
.bounds(Option<[f64; 2]>) .candle_width(u16) .gap(u16) .block(Block)
.style(Style) .bullish_style(Style) .bearish_style(Style)
Candlestick::from_slice(&[Candle])
```

**Demo:** `cargo run -p rstui-widgets --example candlestick_demo`

---

## Waterfall

![Waterfall demo](media/waterfall_demo.gif)

A financial bridge/variance chart: signed steps float from the running
cumulative, with absolute `Total` bars and connectors.

- **Companion types:** `WaterfallStep`, `WaterfallKind` (`Delta`/`Total`),
  `WaterfallDirection` (`Vertical`/`Horizontal`)
- **State model:** pure projection of caller-owned signed steps
  (`WaterfallStep::delta(i64,…)` / `::total(…)`); the cumulative is derived.

```rust
Waterfall::new(impl IntoIterator<Item = WaterfallStep>)
.max(Option<u64>) .direction(WaterfallDirection) .bar_gap(u16) .block(Block)
.rise_style(Style) .fall_style(Style) .total_style(Style) .connector_style(Style) .label_style(Style)
Waterfall::from_slice(&[WaterfallStep])
.hit_test(area, point) -> Option<BarHit>
```

The running sum uses `i128` so opposite deltas still cancel when
intermediate values exceed `i64`. Click a bar or label slot to get its
input step through `hit.index()`. A connector in a gap has no target.

**Demo:** `cargo run -p rstui-widgets --example waterfall_demo`

---

## Funnel

![Funnel demo](media/funnel_demo.gif)

Show the value at each step of a process, with an optional percentage
relative to the first stage. The default layout stacks centered bands.
Use `.horizontal()` to put stages side by side, with height encoding value.
Use `.reversed()` to start at the bottom or right.

The caller supplies a slice of `FunnelStage` values. Reversing the layout
preserves the source indices and denominator. The first value sets the
scale, with a minimum denominator of one. Later values can display more
than 100% while the band stays within the chart.

```rust
Funnel::new(impl IntoIterator<Item = FunnelStage>)
Funnel::from_slice(&[FunnelStage])
.horizontal() .reversed() .percent(bool)
.block(Block) .style(Style) .bar_style(Style) .label_style(Style)
.stage_area(Rect, usize) -> Option<Rect>
.hit_test(Rect, Position) -> Option<usize>
```

The selection target includes a stage's label and margins, so users can
also select a zero-value stage. Borders are outside all targets. Leading
stages get any extra rows or columns. If the area has fewer cells along
the layout axis than there are stages, only the leading stages appear.

```rust
let funnel = Funnel::from_slice(&stages).horizontal().reversed();
if let Some(index) = funnel.hit_test(area, mouse_position) {
    selected = Some(index);
}
frame.render_widget(funnel, area);
```

**Demo:** `cargo run -p rstui-widgets --example funnel_demo`

---

## BulletChart

![BulletChart demo](media/bullet_chart_demo.gif)

Stephen Few's bullet graph: a measure bar over qualitative range bands with a
target tick — the compact KPI strip.

- **Companion types:** `Bullet`, `BulletChartDirection` (`Horizontal`/`Vertical`)
- **State model:** pure projection of caller-owned `value`/`target`/`ranges`
  per `Bullet`; eighth-block sub-cell measure precision.

```rust
BulletChart::new(impl IntoIterator<Item = Bullet>)    // Bullet::new(value,target,Vec<ranges>,label)
.max(Option<u64>) .direction(BulletChartDirection) .block(Block)
.style(Style) .bar_style(Style) .target_style(Style) .label_style(Style)
BulletChart::from_slice(&[Bullet])
```

**Demo:** `cargo run -p rstui-widgets --example bullet_chart_demo`

---

## Treemap

![Treemap demo](media/treemap_demo.gif)

Area-proportional tiling: each category is a coloured rectangle whose area is
its share, laid out squarified.

- **Companion types:** `TreemapTile`
- **State model:** pure projection of caller-owned weighted tiles
  (`TreemapTile::new(value, Color, label)`); the layout is deterministic.

```rust
Treemap::new(impl IntoIterator<Item = TreemapTile>)   // TreemapTile::new(u64, Color, impl Into<Line>)
.padding(u16) .block(Block) .style(Style) .label_style(Style)
Treemap::from_slice(&[TreemapTile])
.hit_test(area, point) -> Option<usize>
```

The result is an input tile index. A label belongs to its tile and
padding has no target. Layout uses relative weights so switching units
preserves tile positions. Equal weights keep input order. If every
weight is zero, tiles receive equal shares.

**Demo:** `cargo run -p rstui-widgets --example treemap_demo`

---

## Sankey

![Sankey demo](media/sankey_demo.gif)

A left→right flow diagram: nodes are throughput-sized bars in columns, links
are proportional connector bands.

- **Companion types:** `SankeyNode`, `SankeyLink`
- **State model:** pure projection of caller-owned `&[SankeyNode]` +
  `&[SankeyLink]`. Links with a missing endpoint are ignored. Same-column
  and backward links contribute to throughput but draw no band.

```rust
Sankey::new(&[SankeyNode], &[SankeyLink])             // SankeyNode::new(column,label); SankeyLink::new(from,to,value)
.node_width(u16) .block(Block)
.style(Style) .node_style(Style) .link_style(Style) .label_style(Style)
.hit_test(area, point) -> Option<usize>
```

Click a bar or caption to get its input node index. Captions take
precedence where they overlap bars. Connector bands alone have no
target. The layout groups populated columns by ID, preserving empty
space between them. A node in column 65,535 costs the same storage
as a node in column 1.

**Demo:** `cargo run -p rstui-widgets --example sankey_demo`

---

## Gantt

![Gantt demo](media/gantt_demo.gif)

A project-timeline chart: one labelled bar per task on a shared time axis,
with a progress fill and a today marker.

- **Companion types:** `GanttTask`
- **State model:** pure projection of caller-owned task spans + progress
  (`GanttTask::new(start, end, label).progress(u16)`); no date math (caller
  supplies integer time units, the [Calendar](forms-and-data.md#calendar)
  discipline).

```rust
Gantt::new(impl IntoIterator<Item = GanttTask>)
.range(Option<(u64, u64)>) .today(Option<u64>) .block(Block)
.style(Style) .bar_style(Style) .progress_style(Style) .today_style(Style) .label_style(Style)
Gantt::from_slice(&[GanttTask])
```

**Demo:** `cargo run -p rstui-widgets --example gantt_demo`

---

## CalendarHeatmap

![CalendarHeatmap demo](media/calendar_heatmap_demo.gif)

A GitHub-style contribution calendar: weeks as columns, weekdays as rows,
each day an intensity-ramped cell.

- **State model:** pure projection of a caller-owned `&[u64]` day series
  bucketed against `max`; no date math (caller supplies the start weekday and
  month labels, the [Calendar](forms-and-data.md#calendar) discipline).

```rust
CalendarHeatmap::new(&[u64])
.start_weekday(u8) .max(Option<u64>) .levels([Style; 5])
.weekday_labels(bool) .months(Vec<(usize, String)>) .cell(char) .block(Block) .style(Style)
```

**Demo:** `cargo run -p rstui-widgets --example calendar_heatmap_demo`

---

## StackedBarChart

![StackedBarChart demo](media/stacked_bar_chart_demo.gif)

Multi-series labelled bars, **stacked** or **grouped** — the
[BarChart](forms-and-data.md#barchart) composition additive, eighth-block
sub-cell precise.

- **Companion types:** `StackedBar`, `StackMode` (`Stacked`/`Grouped`),
  `BarChartDirection` (reused from [BarChart](forms-and-data.md#barchart))
- **State model:** pure projection of caller-owned per-category segments
  (`StackedBar::new(label, Vec<(u64, Color)>)`).

```rust
StackedBarChart::new(impl IntoIterator<Item = StackedBar>)
.mode(StackMode) .direction(BarChartDirection) .max(Option<u64>)
.bar_width(u16) .bar_gap(u16) .block(Block) .style(Style) .label_style(Style)
StackedBarChart::from_slice(&[StackedBar])
.hit_test(area, position) -> Option<BarHit>
```

A visible segment returns `BarHit::Segment { bar, segment }` with both
input indices. If two segments overlap at a cell boundary, the visible
color determines which segment receives the click. Label slots return
`BarHit::Label(bar)`. Both horizontal and vertical layouts use the same
geometry for painting and pointer events. For a grouped chart wider than
the terminal, leading segments remain visible and the rest are clipped.

**Demo:** `cargo run -p rstui-widgets --example stacked_bar_chart_demo`

---

## Plot

![Plot demo](media/plot_demo.gif)

Overlay typed marks on shared axes. The [worked example](../../crates/rstui-widgets/examples/plot_demo.rs) draws observations, a forecast range and a peak label on one scale.

- **Companion types** `PlotArea`, `PlotLayer`, `PlotMark`, `PlotScale`, `PlotTick`, `ScaleKind`, `BandPoint`, `AreaStack`, `AreaMode`, `StackError` and `TrendLine`.
- **State model** Borrow immutable series. Prepare stacks and fits when the data changes, and reuse the same layout for mouse input, keyboard focus and annotations.

```rust
Plot::new(x: PlotScale, y: PlotScale)
.layers(&[PlotLayer]) .axes(bool) .ticks(x: &[PlotTick], y: &[PlotTick])
.styles(base: Style, axis: Style) .grid(Style)
.layout(area: Rect) -> PlotArea
.render_layers(area: Rect, buf: &mut Buffer, layers: impl IntoIterator<Item = PlotLayer>)
PlotLayer::new(PlotMark, Style).symbol(char)
PlotScale::linear(start, end)
PlotScale::time(start_seconds, end_seconds)
PlotScale::log(start, end) -> Option<PlotScale>
PlotScale::categories(count)
```

**Demo** `cargo run -p rstui-widgets --example plot_demo`

### Choose a projection and paint order

Use one domain per axis for every layer. Numeric and time scales can run
in either direction. A log scale requires distinct positive endpoints.
Supply `PlotTick` labels for category names or localized timestamps.
Category coordinates are zero-based indices. `PlotScale::color`
interpolates between two RGB stops using the same transform.

Layers paint back to front. For a line over an area, supply the same
points to `PlotMark::Area` and `PlotMark::Line`. Place `Points` or
`ErrorBars` above them. An invalid coordinate breaks the path. Choose
a positive baseline for log scales. A `Region` patches styles without
replacing earlier glyphs. Add rules and a `Label` last. The JSON and
A2UI `AreaChart` projections use fills to zero followed by series edges.

Use `plot.layout(area)` to get data bounds in cells. Convert a pointer
with `value_at` or a data point with `position`. `facet` divides a body
into rows and columns with shared scales. `inset` projects a data rectangle.
Pass those rectangles to another plot or any widget.

### Prepare stacks and trends

Use `BandPoint::new(x, a, b)` for a difference band or an error interval.
For a stack, give `AreaStack::update` aligned series with strictly
increasing X. Negative and positive contributions accumulate separately.
`AreaMode::Percent` normalizes each side independently. A failed update
retains the prior series. Reusing the same capacity avoids allocations.
`TrendLine::fit` skips non-finite observations and returns two endpoints
suitable for a line layer. Constant X has no unique fit.

```rust
let mut stack = AreaStack::default();
stack.update(&[&cpu, &io], AreaMode::Value)?;
let [low, high] = stack.bounds();
let layers = [
    PlotLayer::new(PlotMark::Band(stack.band(0).unwrap()), cpu_style),
    PlotLayer::new(PlotMark::Band(stack.band(1).unwrap()), io_style),
];
let plot = Plot::new(time, PlotScale::linear(low, high)).layers(&layers);
frame.render_widget(plot, area);
```

---

### Streaming observations

Use `TimeSeries::push` when a single sample arrives. For ordered batches
use `push_batch(&samples)` to update the affected index ranges together.
Both reuse the ring and preserve the earlier sample on a tie. See
[Keep peaks while sampling](../building-apps.md#keep-peaks-while-sampling)
and the [live replay](../benchmarking.md#live-telemetry-with-a-linked-table).

## PlotLegend

![PlotLegend demo](media/plot_legend_demo.gif)

Show one row per series with a marker, visibility and an optional value. Use the same widget beside a plot or as a floating readout at the active sample.

- **Companion types** `LegendItem`, `LegendAction` and [`PlotCursor`](../building-apps.md#link-a-live-chart-and-table).
- **State model** Borrow rows from the reducer. Keep series IDs stable when reordering. Up and Down move focus, Space toggles a series and Enter isolates it. Hidden rows remain selectable.

```rust
PlotLegend::new(&[LegendItem])
.window(top: usize, focus: Option<usize>)
.styles(base: Style, selected: Style, hidden: Style)
.key(KeyEvent) -> Option<LegendAction>
.hit_test(Rect, Position) -> Option<LegendAction>
.placement(area: Rect, anchor: Position, width: u16) -> Rect
LegendItem::new(id: u64, label: &str, style: Style)
.value(&str) .symbol(char) .visible(bool)
```

**Demo** `cargo run -p rstui-widgets --example plot_legend_demo`

---

## WaffleChart

![WaffleChart demo](media/waffle_chart_demo.gif)

Compare shares of a whole on a grid. Fill from the bottom left using cumulative rounding so the tiles account for the full quantity. The default grid fits 100 units and shrinks for narrow panes.

- **Companion types** `Slice` is shared with `PieChart`.
- **State model** Pass the slice index from `hit_test` back to `selected`. Gaps and unused space return `None`. Use different symbols and a legend for monochrome displays.

```rust
WaffleChart::new(&[Slice])
.grid(cols: u16, rows: u16) .gaps(on: bool)
.symbols(&[char]) .selected(Option<usize>)
.styles(base: Style, emphasis: Style)
.hit_test(Rect, Position) -> Option<usize>
```

**Demo** `cargo run -p rstui-widgets --example waffle_chart_demo`

### Swarm plots and vectors

![Two groups of queue times with coincident observations separated](media/swarm_demo.gif)

Call `DotLayout::prepare(plot.layout(area), points, Dodge::Vertical)` after
a data, scale or size change. This keeps time on the horizontal axis and
moves coincident observations up or down. Use `Dodge::Horizontal` for a
vertical value axis, or `Dodge::Overlay` to draw overlapping bubbles.
`PlotDot` includes a radius and stable ID. Inspect `crowded()` for points
that could not fit. `hit_test` returns the visible ID even when dots overlap.
A prepared layer skips drawing if its bounds or scales no longer match.

Use `PlotMark::Dots(&layout)` in one layer and `PlotMark::Arrows(&vectors)`
in another. Vectors can be drawn as plain `Segments` too. A clipped endpoint
loses its arrowhead. For ridgelines, place one `Ridge(points, base, gain)`
per group. The baseline and scaled heights share the plot's Y axis.

**Demo** `cargo run -p rstui-widgets --example swarm_demo`

---

## PolarPlot

![PolarPlot demo](media/polar_plot_demo.gif)

Combine points, paths, spokes, arcs and labels using angle and radius scales. Ticks draw labeled spokes or rings. The projection accounts for rows being about twice as tall as columns are wide.

- **Companion types** `PolarArea`, `PolarLayer`, `PolarMark`, `PlotScale`, `PlotTick`, `Sunburst`, `SunNode`, `SunError`.
- **State model** Use `layout` for hit tests and prepared layers. The default sweep runs clockwise from twelve o’clock. Pass turns to `sweep` and values in your own scale to the marks.

```rust
PolarPlot::new(angle: PlotScale, radius: PlotScale)
.hole(fraction: f64) .sweep(start: f64, span: f64)
.ticks(angles: &[PlotTick], radii: &[PlotTick])
.styles(labels: Style, grid: Style) .layers(&[PolarLayer])
.layout(Rect) -> PolarArea
PolarArea::position(angle: f64, radius: f64) -> Option<Position>
PolarArea::value_at(Position) -> Option<(f64, f64)>
PolarLayer::new(mark: PolarMark, style: Style).symbol(char)
```

**Demo** `cargo run -p rstui-widgets --example polar_plot_demo`

### Sunburst

![Disk space by category and folder](media/sunburst_demo.gif)

Send `SunNode` records in preorder. Each root has depth zero. Give each
record its **own** weight, excluding its children. For example, a group
folder containing only two subfolders of sizes 12 and 8 has weight zero
and `total(group_id)` returns 20. A group with additional direct files
leaves the corresponding share blank on the next ring.

```rust
tree.prepare(plot.layout(area), rows.iter().copied(), root)?;
let layers = [PolarLayer::new(PolarMark::Sunburst(&tree, selection), emphasis)];
frame.render_widget(plot.layers(&layers), area);
```

Use `hit_test(position)` for selection. Pass that ID as the next root to
drill in or use `parent(id)` to drill out. Rebuild after data, root or
viewport changes. A mismatched layout skips the prepared mark. Reuse
the same IDs for a text outline on smaller screens. For a table-backed
hierarchy, iterate `TreeRows`, skip detail entries and use the depth
from `CellSource::outline`.

**Demo** `cargo run -p rstui-widgets --example sunburst_demo`

### Hex bins and density contours

![Two layers prepared from the same observations](media/field_demo.gif)

`PlotField` stores one numeric value per terminal cell. Pick a method
according to the question you want the chart to answer.

| Method | Result |
|---|---|
| `hex_bins(layout, points, pitch)` | Number of observations in each bin. The horizontal pitch is in columns. Cells belong to the nearest center in a [staggered grid](https://www.redblobgames.com/grids/hexagons/). |
| `density(layout, points, radius)` | Local concentration. A radius of zero counts each cell. Positive radii apply two rectangular smoothing passes with zero padding beyond the viewport. |
| `sample(layout, f)` | A scalar function evaluated in data coordinates. Nonfinite values leave holes. |

```rust
field.hex_bins(plot.layout(area), samples.iter().copied(), 6);
let palette = [
    FieldBand::new(1., '░', low_style),
    FieldBand::new(8., '█', high_style),
];
assert!(field.palette(&palette, FieldMode::Filled));
let layers = [PlotLayer::new(PlotMark::Field(&field), Style::new())];
frame.render_widget(plot.layers(&layers), area);
```

Pass increasing thresholds to `palette`. Invalid thresholds preserve the
current palette. Recolor without recomputing the samples. Use
`FieldMode::Contours` to outline bands where the neighboring value falls
into a lower band. `hit_test` returns the visible band's index and
`value_at` returns the underlying value, even between contour lines.
Recompute on changes to the data, bounds or plot scales.

**Demo** `cargo run -p rstui-widgets --example field_demo`

### Offline map projections

![A Pacific survey crossing the date line](media/map_demo.gif)

Use `MapProjection::plate_carree()` for a grid of equally spaced
parallels or `MapProjection::web_mercator()` for a square world.
Pass longitude first, then latitude in degrees. Supply your own
coordinates and labels. The math follows the spherical forms of
[Plate Carrée](https://proj.org/en/stable/operations/projections/eqc.html)
and [Web Mercator](https://proj.org/en/stable/operations/projections/webmerc.html)
with X and Y scaled to degrees for the plot axes. The latter clamps
the polar regions at the edge of the square.

```rust
let map = MapProjection::web_mercator().centered(180.);
let [x, y] = map.scales();
let plot = Plot::new(x, y);
segments.clear();
map.append(route.iter().copied(), &mut segments);
let layers = [PlotLayer::new(PlotMark::Segments(&segments), route_style)];
frame.render_widget(plot.layers(&layers), area);
let geo = plot.layout(area).value_at(pointer)
    .and_then(|(x, y)| map.inverse(x, y));
```

`append` splits paths across the two map edges. Add intermediate
coordinates when following a curve. Use a text list of geographic
locations for small viewports.

**Demo** `cargo run -p rstui-widgets --example map_demo`

### Nearest observations and triangulation

![Voronoi boundaries and Delaunay links for eight stations](media/mesh_demo.gif)

Use `PlotMesh` when the user should be able to click anywhere in the plot,
including space between observations. For a hit *inside* a visible dot,
use [DotLayout](#swarm-plots-and-vectors) instead.

```rust
mesh.prepare(plot.layout(area), observations.iter().copied());
mesh.triangulate(); // optional for picking and Voronoi outlines
let layers = [
    PlotLayer::new(PlotMark::Delaunay(&mesh), line_style).symbol('·'),
    PlotLayer::new(PlotMark::Points(&points), point_style),
];
frame.render_widget(plot.layers(&layers), area);
let selected_id = mesh.nearest(pointer);
```

The sites are `PlotDot` centers, in displayed cells. Duplicate cells keep
the first visible sample. Distance treats a terminal row as two columns.
Ties prefer the topmost site and then the leftmost. `nearest_index` gives
the input index for a tooltip. After preparation, both lookups take constant
time. The index uses a [separable distance transform](https://theoryofcomputing.org/articles/v008a019/).
Use `PlotMark::Voronoi(&mesh)` to show the boundaries.

Call `triangulate` after preparation for [Delaunay](https://doc.cgal.org/latest/Triangulation_2/index.html)
links. `edges` and `triangles` return stable IDs. Collinear sites form a
chain. For sites on the same circle the coordinate order breaks the tie.
Both layers replay precomputed row runs, so redraws cost the same even
when many sites occupy each cell.

**Demo** `cargo run -p rstui-widgets --example mesh_demo`

### Network layouts

![Two services with pinned centers and linked consumers](media/network_demo.gif)

`ForceLayout` takes `PlotDot` nodes in the unit square and undirected
links keyed by stable node IDs. Use `ForceLayout::seed` for a deterministic
initial arrangement. Anchors stay in place when pinned and continue to
influence the other nodes. `step()` returns the maximum distance traveled
by a node. Stop requesting ticks once movement settles or your step budget
runs out.

```rust
let points = (0..64).map(|i| ForceLayout::seed(i as u64, i, 64));
let mut graph = ForceLayout::new(points, (1..64).map(|i| (i / 2, i)))?;
graph.pin(0, 0.5, 0.5);
for _ in 0..120 {
    if graph.step() < 1e-5 { break; }
}
let layers = [
    PlotLayer::new(PlotMark::Segments(graph.segments()), link_style),
    PlotLayer::new(PlotMark::Points(graph.points()), node_style),
];
```

The simulation uses springs, centering, damped motion and local repulsion.
A grid limits interactions to nearby cells. A crowded bucket with over
16 members contributes its weighted center. The [interactive network
example](../../crates/rstui/examples/network.rs) uses keyboard selection,
dragging and optional [Voronoi regions](#nearest-observations-and-triangulation)
to map terminal positions to sites.

**Demo** `cargo run -p rstui-widgets --example network_demo`

**Interactive** `cargo run --release -p rstui --example network`
