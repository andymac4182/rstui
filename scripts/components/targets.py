"""Borrow the exact widget, data, layout and screen used by a render fixture.

This is a separate profiling build. Pointer queries must not warm the render
cache or add overhead to normal widget timing. Query results stay borrowed
or inline so the test does not charge an application's owned edit or URL
to the read that resolved its target.
"""

# Each row names a method, arguments in the injected call, and concrete
# widget implementations. Keep the inventory explicit so removing a widget
# or moving a method without updating its probe fails the build.
QUERIES = [
    ("hit_test", "area, point", """
        BarChart ChannelList CodeBlock DiffView DocumentOutline ExampleTabs FacetMenu FilterBar
        Funnel GeneratedForm Heatmap Histogram Inspector MessageFeed PageControls
        PieChart PlotLegend RepeatableForm ResourceView RouteOutlet Sankey
        StackedBarChart SyncStatus Treemap VirtualList VirtualGrid VirtualMasonry
        WaffleChart Waterfall
    """),
    ("intent_at", "point, area", """
        AgentTree Artifact Confirmation EnvVars MediaCard ModelSelector
        PendingActions PromptInput RunStatus StackTrace Suggestions
    """),
    ("hit", "area, point", "ColumnMenu Combobox DataTable ErrorSummary KeymapView VirtualTable"),
    ("row_at", "area, point", "List Tree"),
    ("event_at", "area, point", "AgendaView DayView MonthView WeekView"),
    ("row_rect", "area, point", "AgendaView"),
    ("band_event_at", "area, point", "DayView WeekView"),
    ("band_day_at", "area, point", "WeekView"),
    ("slot_at", "area, point", "WeekView"),
    ("day_at", "area, point", "Calendar MonthView"),
    ("month_at", "area, point", "YearView"),
    ("minute_at", "area, point", "DayView TimePicker"),
    ("target_at", "area, point", "DateNavigator"),
    ("minute_at_in", "area, screen, point", "TimePicker"),
    ("day_at", "area, screen, point", "DatePicker"),
    ("hit", "area, screen, point", "DateRangePicker"),
    ("option_at", "area, screen, point", "Select"),
    ("value_at", "area, point", "Slider"),
    ("state.value_at", "area, point.x", "RangeSlider"),
    ("position_at", "area, point", "Scrollbar"),
    ("contains_divider", "area, point", "SplitPane"),
    ("resize_to", "area, point", "SplitPane"),
    ("placement", "area, point, 32", "PlotLegend"),
    ("target", "area, point", "VirtualTable"),
    ("layout(area).value_at", "point", "Plot PolarPlot"),
    ("column_resize_at", "area, point", "DataTable Grid Table VirtualTable"),
    ("row_resize_at", "area, point", "Grid"),
    ("resize_at", "area, point", "Drawer"),
    ("header_cell_at", "area, point", "Table"),
    ("cell_to_doc", "area, point", "Editor"),
    ("tab_at", "area, point", "Tabs"),
    ("crumb_at", "area, point", "Breadcrumb"),
    ("link_at", "point, area", "DiagramView"),
    ("with_link_at", "point, area, |index, url| (index, url.len())", "Markdown Mermaid"),
]


MODELS = [
    ("rstui-core", "VirtualAxis::item_at", "rows.item_at(810_000_000 + usize::from(point.y))"),
    ("rstui-widgets", "AxisWindow::hit", "window.hit(usize::from(point.y))"),
    ("rstui-widgets", "MarkdownDocument::link_at", "doc.link_at(point, area, 600)"),
    ("rstui-widgets", "MarkdownDocument::task_at", "doc.task_at(point, area, 600)"),
    ("rstui-keymap", "ShortcutPreferences::hit_test", "shortcuts.hit_test(area, point)"),
    ("rstui-jsonui", "HitMap::at", "hits.at(point)"),
    ("rstui-widgets", "DotLayout::hit_test", "dots.hit_test(point)"),
    ("rstui-widgets", "PlotMesh::nearest", "mesh.nearest(point)"),
    ("rstui-widgets", "PlotMesh::nearest_index", "mesh.nearest_index(point)"),
    ("rstui-widgets", "PlotField::hit_test", "bins.hit_test(point)"),
    ("rstui-widgets", "PlotField::value_at", "bins.value_at(point)"),
    ("rstui-widgets", "Sunburst::hit_test", "tree.hit_test(point)"),
]


def models(source, names):
    blocks = []
    for package, name, expr in MODELS:
        idx = len(names)
        names.append((package, name))
        blocks.append(interval(idx, expr, "area"))
    return source.replace("// TARGET_QUERIES", "".join(blocks))


def inventory():
    return {f"{widget}::{method}" for method, _, widgets in QUERIES
            for widget in widgets.split()} | {name for _, name, _ in MODELS}


def inject(package, widget, names):
    """Separate intervals isolate methods that share a widget."""
    blocks = []
    for method, args, owners in QUERIES:
        if widget not in owners.split():
            continue
        idx = len(names)
        names.append((package, f"{widget}::{method}"))
        blocks.append(interval(idx, f"self.{method}({args})", "buf.area()"))
    return "".join(blocks)


def interval(idx, expr, screen):
    return f"""
        {{
            let screen = {screen};
            let point = rstui_core::probe::pointer({idx}, area);
            let _sample = rstui_core::probe::begin({idx}, screen);
            let _ = std::hint::black_box({expr});
        }}"""
