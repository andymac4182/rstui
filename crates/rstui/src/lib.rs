//! Build a terminal application with one dependency.
//!
//! ```
//! use rstui::prelude::*;
//!
//! struct Hello;
//! impl App for Hello {
//!     type Message = ();
//!     fn on_event(&self, event: Event) -> Option<()> {
//!         matches!(event, Event::Key(_)).then_some(())
//!     }
//!     fn update(&mut self, _: ()) -> Cmd<()> { Cmd::quit() }
//!     fn view(&self, frame: &mut Frame<'_>) {
//!         frame.render_widget(Paragraph::new("Hello"), frame.area());
//!     }
//! }
//! assert!(Harness::new(Hello, 100, 32).snapshot().contains("Hello"));
//! // In an interactive main function, call rstui::run(Hello)?;
//! ```
//!
//! The default features include data loading, JSON persistence, themes and
//! keyboard shortcuts. Enable `http`, `sqlite`, `code` or `async` as needed.
//! The `full` feature selects them all. Use `default-features = false` for
//! the terminal, runtime and widget set alone.

#[cfg(feature = "code")]
pub use rstui_code as code;
pub use rstui_core as core;
pub use rstui_crossterm as terminal;
#[cfg(feature = "data")]
pub use rstui_data as data;
#[cfg(feature = "keymap")]
pub use rstui_keymap as keymap;
pub use rstui_runtime as runtime;
#[cfg(feature = "theme")]
pub use rstui_theme as theme;
pub use rstui_widgets as widgets;

mod cached_app;
pub use cached_app::CachedApp;

#[cfg(feature = "data")]
pub mod json_form;
#[cfg(feature = "data")]
pub use json_form::{JsonAnswers, JsonForm, JsonFormError};
#[cfg(feature = "data")]
mod reading_session;
#[cfg(feature = "data")]
pub use reading_session::ReadingSession;
#[cfg(all(feature = "data", feature = "keymap"))]
mod shortcut_settings;
#[cfg(all(feature = "data", feature = "keymap"))]
pub use shortcut_settings::{ShortcutSettings, ShortcutSettingsError};
#[cfg(feature = "data")]
mod sync_panel;
#[cfg(feature = "data")]
pub use sync_panel::sync_status;
#[cfg(feature = "data")]
mod table_settings;
#[cfg(feature = "data")]
pub use table_settings::TableSettings;

/// Frequently used building blocks. The complete API is also available
/// through the individual module re-exports.
pub mod prelude {
    pub use crate::CachedApp;
    #[cfg(feature = "code")]
    pub use crate::code::{
        CodeBlock, CodeDocument, CodeHit, CopyCode, Diff, DiffDocument, DiffLayout, DiffLocation,
        DiffRowKind, DiffSide, DiffView, Language, LexState, LineLexer, SemanticSpan, SyntaxKind,
        SyntaxStyles, line_tokens,
    };
    pub use crate::core::{
        Alignment, Buffer, Cell, Color, Constraint, Direction, Event, FocusId, FocusRing, Frame,
        KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Layout, Line, Margin, Modifier, MouseButton,
        MouseEvent, MouseEventKind, Placement, Position, PreparedRows, Rect, RequestId, Reveal,
        RowCache, ScrollState, Size, Span, Style, Stylize, Text, TextArea, TextEdit, ViewAnchor,
        VirtualAxis, Widget, WidgetCache,
    };
    #[cfg(feature = "http")]
    pub use crate::data::HttpClient;
    #[cfg(feature = "data")]
    pub use crate::data::{
        AppDir, Batcher, CachePolicy, CacheSnapshot, CacheTime, Change, ChannelHistory,
        CheckpointFailure, Collection, ConnectionState, Contact, ContactTicket, DataError,
        Debounce, DeliveryReply, DeliveryRequest, Derived, DiscardPermit, Document,
        DocumentRevision, DurableOutbox, EditJournal, EnqueueError, Feed, FeedState, Fetch,
        GroupTotals, Guard, Hydration, JoinByKey, JsonFile, JsonLines, LinkError, Location,
        Navigation, Outbox, Pace, PacedJob, Pacer, PacerStats, Page, PageChange, PageLoader,
        PageReply, PageShift, PageTarget, Pages, Persisted, PrefetchQueue, Projection, QueryGraph,
        QueryGraphError, QueryObserver, QueryStep, RateLimit, Reachability, Reply, ResourceCache,
        Retry, RetryState, RouteAction, RouteLink, RouteStack, RouteTicket, Router, SaveReply,
        SaveStatus, SecondaryIndex, SourceChange, Store, Subscription, SyncFailure, SyncOutcome,
        SyncQueue, SyncReply, SyncWork, Totals, WorkTicket, WriteBatch,
    };
    #[cfg(feature = "sqlite")]
    pub use crate::data::{HistoryCursor, HistoryEntry, SqliteStore};
    #[cfg(feature = "keymap")]
    pub use crate::keymap::{
        Action, BindingConflict, BindingInfo, Chord, Dispatch, HeldKey, HeldKeys, KeySequence,
        Keymap, Keymaps, PreferenceChange, Recording, ShortcutPreferences, ShortcutRecorder,
        ShortcutStyle,
    };
    pub use crate::runtime::{App, Cmd, Harness};
    #[cfg(feature = "async")]
    pub use crate::runtime::{MessageInbox, MessageSender};
    pub use crate::widgets::{
        AgendaIndex, AgendaView, AreaMode, AreaStack, ArrayError, ArrayHit, AxisBand, AxisWindow,
        BandPoint, Block, Borders, Breadcrumb, Button, Calendar, CalendarEvent, CalendarMonth,
        Callout, Canvas, CanvasPixels, CellEdit, CellEdits, CellKey, CellSource, CellValue,
        Channel, ChannelList, ChannelStyle, CheckState, Checkbox, Choice, ChoiceRequest, Column,
        ComboAction, ComboState, Combobox, CrosshairStyle, Crossing, DataColumn, DataProjection,
        DataRow, DataTable, DataTableHit, DataTableState, DatePicker, DateRangeField, DateRangeHit,
        DateRangePicker, DateRangeState, DateRangeValue, DayView, DiagramView, DocumentBlock,
        DocumentCursor, DocumentKind, DocumentOutline, DocumentPosition, DocumentTask, Dodge,
        DotLayout, Drag, DragRelease, Drawer, DrawerSide, EditError, EditableCells, ErrorSummary,
        ExampleHit, ExampleMode, ExampleTabs, FacetIndex, FacetMenu, FacetSelection, FacetValue,
        Facets, FeedEntry, FeedHistory, FeedHit, FeedStyle, FieldBand, FieldFeedback, FieldKind,
        FieldMode, FieldPlacement, FieldSpec, FilterBar, FilterHit, FilterStyle, ForceError,
        ForceLayout, Form, FormAction, FormArray, FormModel, FormState, Frontmatter, GeneratedForm,
        Grid, Input, JsonCanvas, LaneLayout, LegendAction, LegendItem, List, ListItem,
        MapProjection, Markdown, MarkdownDocument, MarkdownExamples, Mermaid, MessageFeed,
        MessageRow, MonthView, NumberField, NumberInput, PageAction, PageControls, PageState,
        Paragraph, PasteError, Pin, Plot, PlotArea, PlotCursor, PlotDot, PlotField, PlotLayer,
        PlotLegend, PlotMark, PlotMesh, PlotSample, PlotScale, PlotTick, PlotVector, PolarArea,
        PolarLayer, PolarMark, PolarPlot, Predicate, PreparedDiagram, ProjectionCache, RangeSlider,
        RangeState, RangeTick, RenderCache, RepeatableForm, ResizeDrag, ResourceAction,
        ResourcePhase, ResourceStatus, ResourceView, RouteHit, RouteOutlet, Row, RowLink,
        RowOutline, RowRanges, RowScope, RowSource, SampleError, SampledLine, ScaleKind,
        SchemaError, SearchMode, Slice, SortDirection, SortKey, StackError, Structurizr,
        Submission, SubmitBlocked, SunError, SunNode, Sunburst, SyncAction, SyncPhase, SyncStatus,
        Table, TableControls, TableEditor, TableLayout, TableModel, TablePaste, TableQuery,
        TableTarget, TableTree, Tabs, TextMark, TextMarks, TimePicker, TimeSeries, TreeError,
        TreeMarker, TreeRows, TreeSource, TrendLine, Validation, VirtualGrid, VirtualList,
        VirtualMasonry, VirtualTable, VisualRow, WaffleChart, WeekView, Wrap, fuzzy_rank,
    };
    #[cfg(feature = "data")]
    pub use crate::{
        JsonAnswers, JsonForm, JsonFormError, ReadingSession, TableSettings, render_work_status,
        sync_status,
    };
    #[cfg(all(feature = "data", feature = "keymap"))]
    pub use crate::{ShortcutSettings, ShortcutSettingsError};
}

/// Run a full-screen application with up to four background workers.
/// Workers start on demand. Delayed commands share one timer queue. Render
/// caches live for this run and are released on exit or unwind. Use
/// [`runtime::Harness`] to test the same reducer without a terminal.
pub fn run<A: runtime::App>(app: A) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    run_with(app, terminal::LifecycleOptions::default())
}

/// Run with the same workers, terminal settings and caches as [`run`].
/// The observer receives state-ready and frame timings for each input
/// batch. See [`runtime::FrameMetrics::input_to_update`].
pub fn run_with_observer<A: runtime::App>(
    app: A,
    observer: &mut dyn runtime::FrameObserver,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    widgets::RenderCache::new().scope(|| {
        terminal::run_app_pooled_with_observer(
            app,
            terminal::LifecycleOptions::default(),
            std::num::NonZeroUsize::new(4).unwrap(),
            observer,
        )
    })
}

/// Run with explicit terminal options and the default worker limit.
pub fn run_with<A: runtime::App>(
    app: A,
    options: terminal::LifecycleOptions,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    run_pooled(app, options, std::num::NonZeroUsize::new(4).unwrap())
}

/// Choose a worker limit and terminal options. Keep independent tasks in
/// separate commands and use bounded feeds for long-lived streams.
/// See [`runtime::run_pooled`] for scheduling and shutdown behavior.
pub fn run_pooled<A: runtime::App>(
    app: A,
    options: terminal::LifecycleOptions,
    workers: std::num::NonZeroUsize,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    widgets::RenderCache::new().scope(|| terminal::run_app_pooled(app, options, workers))
}

/// Run a cached full-screen application on the caller's Tokio runtime.
///
/// Await on the UI thread or a local task. Each app owns a [`CachedApp`]
/// for the lifetime of the run. The future is thread-local, while messages
/// returned from workers can cross threads.
#[cfg(feature = "async")]
pub async fn run_async<A: runtime::App>(app: A) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    run_async_with(app, terminal::LifecycleOptions::default()).await
}

/// Like [`run_async`] with explicit terminal settings.
#[cfg(feature = "async")]
pub async fn run_async_with<A: runtime::App>(
    app: A,
    options: terminal::LifecycleOptions,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    terminal::run_app_async_with(CachedApp::new(app), options)
        .await
        .map(CachedApp::into_inner)
}

/// Run like [`run_async`] and accept live updates from a [`runtime::MessageInbox`].
///
/// A burst can share a single repaint. Each message still goes through
/// [`runtime::App::update`] in FIFO order. The caller owns the inbox. Drop
/// or close it on return to release waiting producers before joining them.
/// For custom terminal options use [`terminal::run_app_async_with_inbox`]
/// with a [`CachedApp`].
#[cfg(feature = "async")]
pub async fn run_async_with_inbox<A: runtime::App>(
    app: A,
    inbox: &mut runtime::MessageInbox<A::Message>,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    terminal::run_app_async_with_inbox(
        CachedApp::new(app),
        terminal::LifecycleOptions::default(),
        inbox,
    )
    .await
    .map(CachedApp::into_inner)
}

/// Run [`run_async`] with a borrowed observer, for example an input
/// trace or a profiler. Callbacks run on the same task as the UI.
/// The caller can read the collected measurements after the app exits.
#[cfg(feature = "async")]
pub async fn run_async_with_observer<A: runtime::App, O: runtime::FrameObserver + ?Sized>(
    app: A,
    observer: &mut O,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    terminal::run_app_async_with_observer(
        CachedApp::new(app),
        terminal::LifecycleOptions::default(),
        observer,
    )
    .await
    .map(CachedApp::into_inner)
}

/// Observe [`run_async_with_inbox`] with the same render cache and
/// terminal settings. The observer receives an input timing callback
/// for each report, even if several reports share a single frame.
#[cfg(feature = "async")]
pub async fn run_async_with_inbox_and_observer<
    A: runtime::App,
    O: runtime::FrameObserver + ?Sized,
>(
    app: A,
    inbox: &mut runtime::MessageInbox<A::Message>,
    observer: &mut O,
) -> Result<A, terminal::CrosstermRunError>
where
    A::Message: Send + 'static,
{
    terminal::run_app_async_with_inbox_and_observer(
        CachedApp::new(app),
        terminal::LifecycleOptions::default(),
        inbox,
        observer,
    )
    .await
    .map(CachedApp::into_inner)
}

/// Map a resource to the built-in status label, preserving the distinction
/// between a cold load, a refresh and a failed refresh with usable data.
#[cfg(feature = "data")]
#[must_use]
pub fn phase<V, E>(state: &data::Resource<'_, V, E>) -> widgets::ResourcePhase {
    use widgets::ResourcePhase::*;
    match (
        state.saving,
        state.pending,
        state.error.is_some(),
        state.value.is_some(),
        state.stale,
    ) {
        (true, ..) => Saving,
        (_, true, _, false, _) => Loading,
        (_, true, _, true, _) => Refreshing,
        (_, _, true, false, _) => Failed,
        (_, _, true, true, _) => CachedError,
        (_, _, _, false, _) => Idle,
        (_, _, _, true, true) => Stale,
        _ => Ready,
    }
}

/// Paint [`data::Pacer`] counters using borrowed [`widgets::StatusBar`] segments.
/// Tight widths prioritize live backlog and any rejected inputs. No keys,
/// payloads or error messages are formatted.
#[cfg(feature = "data")]
pub fn render_work_status(
    area: core::Rect,
    buf: &mut core::Buffer,
    stats: data::PacerStats,
    style: core::Style,
) {
    use core::{Span, format_inline};
    let live = format_inline!("{} pending  {} running", stats.pending, stats.running);
    let counts = format_inline!(
        "{} throttled  {} replaced  {} retries",
        stats.throttled,
        stats.coalesced,
        stats.retries
    );
    let dropped = format_inline!("{} rejected", stats.rejected);
    let width = usize::from(area.width);
    let show_counts = width >= live.len() + counts.len() + dropped.len() + 6;
    let show_rejected = stats.rejected != 0 || width >= live.len() + dropped.len() + 2;
    let events = if show_counts { counts.as_str() } else { "" };
    let rejected = if show_rejected { dropped.as_str() } else { "" };
    widgets::StatusBar::render_spans(
        area,
        buf,
        style,
        [
            &[Span::raw(live.as_str())],
            &[Span::raw(events)],
            &[Span::raw(rejected)],
        ],
    );
}
