# Component library

A guide to `rstui-widgets`, shortcut controls and agent controls. Each
one is a **pure projection** of caller-owned state: it implements
`rstui_core::Widget`, stamps glyphs through `Buffer::set_cell`/`set_str`, and
is total (degenerate input clips or no-ops, never panics). The crate is the
worked reference for building your own widget crate
([ADR 0002](../adr/0002-widget-crate-boundary.md)).

- Run `cargo run -p rstui-widgets --example <name>` for a widget demo. Shortcut demos use `-p rstui-keymap`. Agent demos use `-p rstui-ai`. Inspector and profiler demos use `-p rstui-devtools`.
- Every widget has a recorded GIF under [`media/`](media/) (regenerate with
  `cargo xtask record`, see [Recording](../recording.md)).
- The `gallery` composes widgets in one Elm-loop app.
  `cargo run -p rstui-widgets --example gallery`.

For repeated draws, prepare stable content in the model. Use
[`List::from_slice` and `Paragraph::from_text`](core-set.md) to borrow
existing rows and spans. Attach a [`MarkdownCache`](rich-rendering.md#markdown)
to reuse a document when measuring and painting a scrolling viewport.

For large datasets, see [virtual lists](overlays-and-control.md#virtuallist),
[virtual tables](forms-and-data.md#virtualtable) and the
[full-screen inbox](../building-apps.md). The [component audit](../component-performance.md)
covers rendering and complete demo draws separately.

## Reading a widget entry

Each entry states: **purpose**, **companion types**, **state model** (what
caller-owned state it projects — this is the part that matters most), the
**key builder API**, and the **demo** command.

> **State model legend**
> - *pure projection* — reads caller-owned state passed in (`selected`,
>   `focused`, an offset, a `TextEdit`…); the reducer owns and mutates it.
> - *pure layout* — computes child `Rect`s from an area; renders no app data.
> - *owns nothing* — purely decorative; configured by the caller, no state.

## Families

| Family | Widgets | Reference |
|--------|---------|-----------|
| **Core set** | Block, Paragraph, List, Tabs, Gauge, Scrollbar, Spinner, FpsCounter, Table, Checkbox, Button, Radio, Input, Modal, StatusBar, Toast, Tree, Select | [core-set.md](core-set.md) |
| **Rich rendering** | Markdown, Link, Mermaid, Structurizr, JsonCanvas, Extmark, DocumentView, DocumentOutline, ExampleTabs, DiagramView | [rich-rendering.md](rich-rendering.md) |
| **Code** | Editor, Diff, LineNumberGutter, CodeBlock, DiffView | [code.md](code.md) |
| **Forms & data** | Slider, Switch, Form, MaskedInput, Sparkline, BarChart, Calendar, DatePicker, DescriptionList, Badge, Alert, Divider, DataTable, ColumnMenu, Combobox, ErrorSummary, FieldFeedback, NumberInput, RangeSlider, ResourceStatus, VirtualTable, FacetMenu, FilterBar, GeneratedForm, ResourceView, SyncStatus, RepeatableForm, DateRangePicker | [forms-and-data.md](forms-and-data.md) |
| **Calendar app** | MonthView, WeekView, DayView, AgendaView, YearView, TimePicker, EventCard, EventEditor, DateNavigator | [calendar-app.md](calendar-app.md) |
| **Navigation & layout** | Menu, CommandPalette, Tooltip, Breadcrumb, SplitPane, Accordion, Card, Sidebar, Stepper, Pagination, PageControls, RouteOutlet | [navigation-and-layout.md](navigation-and-layout.md) |
| **Overlays & control** | ScrollView, Grid, Align, Popover, Drawer, Skeleton, Avatar, Kbd, HelpOverlay, KeymapView, WhichKey, Flow, VirtualList, VirtualGrid, ShortcutRecorder, VirtualMasonry, ChannelList, MessageFeed, ShortcutPreferences | [overlays-and-control.md](overlays-and-control.md) |
| **Observability** | LineChart, Heatmap, Histogram, StatPanel, FlameGraph, TraceWaterfall, LogStream, DevTools, Inspector | [observability.md](observability.md) |
| **Charts & visualization** | Canvas, ScatterPlot, PieChart, RadarChart, BoxPlot, ViolinChart, Candlestick, Waterfall, Funnel, BulletChart, Treemap, Sankey, Gantt, CalendarHeatmap, StackedBarChart, Plot, PlotLegend, WaffleChart, PolarPlot | [charts.md](charts.md) |
| **Agent controls** | RunStatus, MediaCard, AgentTree, PendingActions | [agent-controls.md](agent-controls.md) |

## Alphabetical index

| Widget | Family | Demo example |
|--------|--------|--------------|
| [Accordion](navigation-and-layout.md#accordion) | nav/layout | `accordion_demo` |
| [AgendaView](calendar-app.md#agendaview) | calendar | `agenda_view_demo` |
| [AgentTree](agent-controls.md#agenttree) | agents | `agent_tree_demo` |
| [Alert](forms-and-data.md#alert) | forms/data | `alert_demo` |
| [Align](overlays-and-control.md#align) | overlays | `align_demo` |
| [Avatar](overlays-and-control.md#avatar) | overlays | `avatar_demo` |
| [Badge](forms-and-data.md#badge) | forms/data | `badge_demo` |
| [BarChart](forms-and-data.md#barchart) | forms/data | `bar_chart_demo` |
| [Block](core-set.md#block) | core | `block_demo` |
| [BoxPlot](charts.md#boxplot) | charts | `box_plot_demo` |
| [Breadcrumb](navigation-and-layout.md#breadcrumb) | nav/layout | `breadcrumb_demo` |
| [BulletChart](charts.md#bulletchart) | charts | `bullet_chart_demo` |
| [Button](core-set.md#button) | core | `button_demo` |
| [Calendar](forms-and-data.md#calendar) | forms/data | `calendar_demo` |
| [CalendarEvent](calendar-app.md#the-calendarevent-model) | calendar | `month_view_demo` |
| [CalendarHeatmap](charts.md#calendarheatmap) | charts | `calendar_heatmap_demo` |
| [Candlestick](charts.md#candlestick) | charts | `candlestick_demo` |
| [Canvas](charts.md#canvas) | charts | `canvas_demo` |
| [Card](navigation-and-layout.md#card) | nav/layout | `card_demo` |
| [ChannelList](overlays-and-control.md#channellist) | overlays | `channel_list_demo` |
| [Checkbox](core-set.md#checkbox) | core | `checkbox_demo` |
| [CodeBlock](code.md#codeblock) | code | `code_block_demo` |
| [ColumnMenu](forms-and-data.md#columnmenu) | forms/data | `column_menu_demo` |
| [Combobox](forms-and-data.md#combobox) | forms/data | `combobox_demo` |
| [CommandPalette](navigation-and-layout.md#commandpalette) | nav/layout | `command_palette_demo` |
| [DataTable](forms-and-data.md#datatable) | forms/data | `data_table_demo` |
| [DateNavigator](calendar-app.md#datenavigator) | calendar | `date_navigator_demo` |
| [DatePicker](forms-and-data.md#datepicker) | forms/data | `date_picker_demo` |
| [DateRangePicker](forms-and-data.md#daterangepicker) | forms/data | `date_range_picker_demo` |
| [DayView](calendar-app.md#dayview) | calendar | `day_view_demo` |
| [DescriptionList](forms-and-data.md#descriptionlist) | forms/data | `description_list_demo` |
| [DevTools](observability.md#devtools) | observability | `devtools_demo` |
| [DiagramView](rich-rendering.md#diagramview) | rich | `diagram_view_demo` |
| [Diff](code.md#diff) | code | `diff_demo` |
| [DiffView](code.md#diffview) | code | `diff_view_demo` |
| [Divider](forms-and-data.md#divider) | forms/data | `divider_demo` |
| [DocumentOutline](rich-rendering.md#documentoutline) | rich | `document_outline_demo` |
| [DocumentView](rich-rendering.md#documentview) | rich | `document_view_demo` |
| [Drawer](overlays-and-control.md#drawer) | overlays | `drawer_demo` |
| [Editor](code.md#editor) | code | `editor_demo` |
| [ErrorSummary](forms-and-data.md#errorsummary) | forms/data | `error_summary_demo` |
| [EventCard](calendar-app.md#eventcard) | calendar | `event_card_demo` |
| [EventEditor](calendar-app.md#eventeditor) | calendar | `event_editor_demo` |
| [ExampleTabs](rich-rendering.md#exampletabs) | rich | `example_tabs_demo` |
| [Extmark](rich-rendering.md#extmark) | rich | `extmark_demo` |
| [FacetMenu](forms-and-data.md#facetmenu) | forms/data | `facet_menu_demo` |
| [FieldFeedback](forms-and-data.md#fieldfeedback) | forms/data | `field_feedback_demo` |
| [FilterBar](forms-and-data.md#filterbar) | forms/data | `filter_bar_demo` |
| [FlameGraph](observability.md#flamegraph) | observability | `flame_graph_demo` |
| [Flow](overlays-and-control.md#flow) | overlays | `flow_demo` |
| [Form](forms-and-data.md#form) | forms/data | `form_demo` |
| [FpsCounter](core-set.md#fpscounter) | core | `fps_counter_demo` |
| [Funnel](charts.md#funnel) | charts | `funnel_demo` |
| [Gantt](charts.md#gantt) | charts | `gantt_demo` |
| [Gauge](core-set.md#gauge) | core | `gauge_demo` |
| [GeneratedForm](forms-and-data.md#generatedform) | forms/data | `generated_form_demo` |
| [Grid](overlays-and-control.md#grid) | overlays | `grid_demo` |
| [Heatmap](observability.md#heatmap) | observability | `heatmap_demo` |
| [HelpOverlay](overlays-and-control.md#helpoverlay) | overlays | `help_overlay_demo` |
| [Histogram](observability.md#histogram) | observability | `histogram_demo` |
| [Input](core-set.md#input) | core | `input_demo` |
| [Inspector](observability.md#inspector) | observability | `inspector_demo` |
| [JsonCanvas](rich-rendering.md#jsoncanvas) | rich | `json_canvas_demo` |
| [Kbd](overlays-and-control.md#kbd) | overlays | `kbd_demo` |
| [KeymapView](overlays-and-control.md#keymapview) | overlays | `keymap_view_demo` |
| [LineChart](observability.md#linechart) | observability | `line_chart_demo` |
| [LineNumberGutter](code.md#linenumbergutter) | code | `line_number_gutter_demo` |
| [Link](rich-rendering.md#link) | rich | `markdown_links_demo` |
| [List](core-set.md#list) | core | `list_demo` |
| [LogStream](observability.md#logstream) | observability | `log_stream_demo` |
| [Markdown](rich-rendering.md#markdown) | rich | `markdown_demo` |
| [MaskedInput](forms-and-data.md#maskedinput) | forms/data | `masked_input_demo` |
| [MediaCard](agent-controls.md#mediacard) | agents | `media_card_demo` |
| [Menu](navigation-and-layout.md#menu) | nav/layout | `menu_demo` |
| [Mermaid](rich-rendering.md#mermaid) | rich | `mermaid_demo` |
| [MessageFeed](overlays-and-control.md#messagefeed) | overlays | `message_feed_demo` |
| [Modal](core-set.md#modal) | core | `modal_demo` |
| [MonthView](calendar-app.md#monthview) | calendar | `month_view_demo` |
| [NumberInput](forms-and-data.md#numberinput) | forms/data | `number_input_demo` |
| [PageControls](navigation-and-layout.md#pagecontrols) | nav/layout | `page_controls_demo` |
| [Pagination](navigation-and-layout.md#pagination) | nav/layout | `pagination_demo` |
| [Paragraph](core-set.md#paragraph) | core | `paragraph_demo` |
| [PendingActions](agent-controls.md#pendingactions) | agents | `pending_actions_demo` |
| [PieChart](charts.md#piechart) | charts | `pie_chart_demo` |
| [Plot](charts.md#plot) | charts | `plot_demo` |
| [PlotLegend](charts.md#plotlegend) | charts | `plot_legend_demo` |
| [PolarPlot](charts.md#polarplot) | charts | `polar_plot_demo` |
| [Popover](overlays-and-control.md#popover) | overlays | `popover_demo` |
| [RadarChart](charts.md#radarchart) | charts | `radar_chart_demo` |
| [Radio](core-set.md#radio) | core | `radio_demo` |
| [RangeSlider](forms-and-data.md#rangeslider) | forms/data | `range_slider_demo` |
| [RepeatableForm](forms-and-data.md#repeatableform) | forms/data | `repeatable_form_demo` |
| [ResourceStatus](forms-and-data.md#resourcestatus) | forms/data | `resource_status_demo` |
| [ResourceView](forms-and-data.md#resourceview) | forms/data | `resource_view_demo` |
| [RouteOutlet](navigation-and-layout.md#routeoutlet) | nav/layout | `route_outlet_demo` |
| [RunStatus](agent-controls.md#runstatus) | agents | `run_status_demo` |
| [Sankey](charts.md#sankey) | charts | `sankey_demo` |
| [ScatterPlot](charts.md#scatterplot) | charts | `scatter_plot_demo` |
| [Scrollbar](core-set.md#scrollbar) | core | `scrollbar_demo` |
| [ScrollView](overlays-and-control.md#scrollview) | overlays | `scroll_view_demo` |
| [Select](core-set.md#select) | core | `select_demo` |
| [ShortcutPreferences](overlays-and-control.md#shortcutpreferences) | overlays | `shortcut_preferences_demo` |
| [ShortcutRecorder](overlays-and-control.md#shortcutrecorder) | overlays | `shortcut_recorder_demo` |
| [Sidebar](navigation-and-layout.md#sidebar) | nav/layout | `sidebar_demo` |
| [Skeleton](overlays-and-control.md#skeleton) | overlays | `skeleton_demo` |
| [Slider](forms-and-data.md#slider) | forms/data | `slider_demo` |
| [Sparkline](forms-and-data.md#sparkline) | forms/data | `sparkline_demo` |
| [Spinner](core-set.md#spinner) | core | `spinner_demo` |
| [SplitPane](navigation-and-layout.md#splitpane) | nav/layout | `split_pane_demo` |
| [StackedBarChart](charts.md#stackedbarchart) | charts | `stacked_bar_chart_demo` |
| [StatPanel](observability.md#statpanel) | observability | `stat_panel_demo` |
| [StatusBar](core-set.md#statusbar) | core | `status_bar_demo` |
| [Stepper](navigation-and-layout.md#stepper) | nav/layout | `stepper_demo` |
| [Structurizr](rich-rendering.md#structurizr) | rich | `structurizr_demo` |
| [Switch](forms-and-data.md#switch) | forms/data | `switch_demo` |
| [SyncStatus](forms-and-data.md#syncstatus) | forms/data | `sync_status_demo` |
| [Table](core-set.md#table) | core | `table_demo` |
| [Tabs](core-set.md#tabs) | core | `tabs_demo` |
| [TimePicker](calendar-app.md#timepicker) | calendar | `time_picker_demo` |
| [Toast](core-set.md#toast) | core | `toast_demo` |
| [Tooltip](navigation-and-layout.md#tooltip) | nav/layout | `tooltip_demo` |
| [TraceWaterfall](observability.md#tracewaterfall) | observability | `trace_waterfall_demo` |
| [Tree](core-set.md#tree) | core | `tree_demo` |
| [Treemap](charts.md#treemap) | charts | `treemap_demo` |
| [ViolinChart](charts.md#violinchart) | charts | `violin_chart_demo` |
| [VirtualGrid](overlays-and-control.md#virtualgrid) | overlays | `virtual_grid_demo` |
| [VirtualList](overlays-and-control.md#virtuallist) | overlays | `virtual_list_demo` |
| [VirtualMasonry](overlays-and-control.md#virtualmasonry) | overlays | `virtual_masonry_demo` |
| [VirtualTable](forms-and-data.md#virtualtable) | forms/data | `virtual_table_demo` |
| [WaffleChart](charts.md#wafflechart) | charts | `waffle_chart_demo` |
| [Waterfall](charts.md#waterfall) | charts | `waterfall_demo` |
| [WeekView](calendar-app.md#weekview) | calendar | `week_view_demo` |
| [WhichKey](overlays-and-control.md#whichkey) | overlays | `which_key_demo` |
| [YearView](calendar-app.md#yearview) | calendar | `year_view_demo` |

## Shared patterns

Every widget in this crate follows the same handful of rules — learn them once:

- **Builder API.** Construct with `new(...)`, configure with chained
  `#[must_use]` methods returning `Self`. Defaults are sensible.
- **Caller-owned state.** A widget never holds app state. `selected`,
  `offset`, `focused`, `open`, a `TextEdit`, a `ScrollState` — all passed in
  by the reducer, which is the only thing that mutates them.
- **`Rect` accessors for nesting.** Containers expose `.inner(area)` /
  `.layout(area)` / `.split(area)` so you render children into the returned
  `Rect`s. There is no child list on the widget.
- **Overlays are opaque via `clear_region`.** `Modal`, `Drawer`, `Popover`,
  `Select`, `CommandPalette`, `Toast`, `HelpOverlay`, `Tooltip` blank their
  rect first, then draw — so they sit cleanly over content. The *focus* half
  of a modal is your `FocusRing` scope stack (see [Core reference](../core-reference.md#focus)).
- **Symbols.** Decorative single-`char` scalars (borders, eighth-blocks,
  spinner frames) map 1:1 to a cell; semantic affordances (checkbox marks)
  take `Cow<str>` so they can be multi-cell and overridable.
- **Total.** Zero-area, oversized, out-of-range — every widget clips or
  no-ops and never panics.

Start with the [core set](core-set.md).
