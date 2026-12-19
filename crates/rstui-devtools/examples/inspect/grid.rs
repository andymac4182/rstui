//! The table and its inspector borrow the same filtered history. No
//! second copy of the rolling log or per-event string formatting.
use rstui_core::Rect;
use rstui_devtools::{
    EventLog, InspectorPanel, PerfSession,
    panels::{TablePanel, ViewportPanel},
};
use rstui_runtime::Frame;
use rstui_widgets::{CellSource, CellValue, Column, Markdown, Pin, TableModel, VirtualTable};

struct Events<'a>(&'a EventLog, u64);

impl CellSource for Events<'_> {
    fn revision(&self) -> u64 {
        self.1
    }
    fn row_count(&self) -> usize {
        self.0.len()
    }
    fn row_id(&self, row: usize) -> u64 {
        self.0.key(row)
    }
    fn row_index(&self, id: u64) -> Option<usize> {
        self.0.locate(id)
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        let key = self.row_id(row);
        let Some(event) = self.0.event(key) else {
            return CellValue::Empty;
        };
        match column {
            0 => i64::try_from(key).ok().map(CellValue::Integer),
            1 => Some(CellValue::Text(event.severity.tag())),
            2 => Some(CellValue::Text(event.target)),
            3 => Some(CellValue::Text(event.name)),
            4 => event
                .duration
                .and_then(|d| i64::try_from(d.as_micros()).ok())
                .map(CellValue::Integer),
            _ => None,
        }
        .unwrap_or(CellValue::Empty)
    }
}

pub(super) struct Grid {
    model: TableModel,
    revision: u64,
}

fn body(area: Rect) -> Rect {
    Rect::new(
        area.x,
        area.y.saturating_add(1),
        area.width,
        area.height.saturating_sub(1),
    )
}

impl Grid {
    pub(super) fn new(log: &EventLog) -> Self {
        let model = TableModel::new(
            &Events(log, 0),
            [
                Column::new(0, "Sequence", 14).pinned(Pin::Start),
                Column::new(1, "Level", 9),
                Column::new(2, "Target", 16),
                Column::new(3, "Event", 20),
                Column::new(4, "Duration (µs)", 14),
            ],
        )
        .unwrap();
        Self { model, revision: 0 }
    }

    pub(super) fn refresh(&mut self, log: &EventLog) {
        self.revision = self.revision.wrapping_add(1);
        // Reuse the event log's projection, including its active filters.
        self.model
            .project(&Events(log, self.revision), Default::default());
    }

    fn table<'a>(&'a self, source: &'a Events<'_>) -> VirtualTable<'a> {
        VirtualTable::new(source, &self.model).offsets(usize::MAX, 0)
    }

    pub(super) fn render(&self, log: &EventLog, frame: &mut Frame<'_>, paused: bool) {
        let area = frame.area();
        let hint = if paused {
            "**Paused**  F12 inspect  Space resume  q quit"
        } else {
            "**Live**  F12 inspect  Space pause  q quit"
        };
        frame.render_widget(
            Markdown::new(hint),
            Rect::new(area.x, area.y, area.width, area.height.min(1)),
        );
        frame.render_widget(self.table(&Events(log, self.revision)), body(area));
    }

    pub(super) fn with_panels<R>(
        &self,
        log: &EventLog,
        frames: &PerfSession,
        area: Rect,
        f: impl FnOnce(&[&dyn InspectorPanel]) -> R,
    ) -> R {
        let source = Events(log, self.revision);
        self.table(&source)
            .with_windows(body(area), |_, rows, cols| {
                let windows = [("Rows", rows), ("Columns", cols)];
                let viewport = ViewportPanel::new(&windows);
                let table = TablePanel::new(&source, &self.model);
                #[cfg(feature = "cache-stats")]
                let stats = rstui_widgets::RenderCache::current_stats().unwrap_or_default();
                f(&[
                    log,
                    frames,
                    &table,
                    &viewport,
                    #[cfg(feature = "cache-stats")]
                    &stats,
                ])
            })
    }
}
