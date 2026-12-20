//! Filter a sorted event log without materializing its rows.
//!
//! Run with `cargo run --release -p rstui --example activity`. Use f to
//! edit a date or time, h to isolate the selected hour, r to reset.
//! Use Space to mark a row or a to mark all matches. Click the checkbox
//! column to do the same. Changing dates keeps checks on hidden rows.
//! Dates and minute labels are prepared once. Events are synthesized by
//! index so even the first and last minutes exercise the full data set.

use rstui::{
    core::{Backend, InlineText},
    prelude::*,
    widgets::{Bar, BarChart, BarChartDirection, TableHit, TableStyle},
};
use std::error::Error;

const DAY: usize = 1_440;
const DAYS: usize = 60;
const PAIR: usize = 1_440_000;
const TOTAL: usize = PAIR * 12 * DAYS;
const TIME: u64 = 3;
const ACCENT: Style = Style::new().fg(Color::Cyan);
const STRONG: Style = ACCENT.add_modifier(Modifier::BOLD);

// Each two-hour block has the same total. Alternate busy and quiet
// periods, preserving a nondecreasing timestamp and duplicate keys.
fn events_in_hour(hour: usize) -> usize {
    let first = 360_000 + (hour / 2 % 12) * 60_000;
    if hour % 2 == 0 { first } else { PAIR - first }
}

fn minute_at(row: usize) -> usize {
    let hour = (row / PAIR) * 2;
    let within = row % PAIR;
    let first = events_in_hour(hour);
    if within < first {
        hour * 60 + within * 60 / first
    } else {
        (hour + 1) * 60 + (within - first) * 60 / (PAIR - first)
    }
}

struct Events {
    dates: Vec<InlineText<12>>,
    times: Vec<InlineText<8>>,
    histogram: Vec<Bar<'static>>,
}

impl Events {
    fn new() -> Self {
        let dates = (1..=DAYS)
            .map(|n| {
                let (month, d) = if n <= 29 { (2, n) } else { (3, n - 29) };
                InlineText::new(format_args!("2028-{month:02}-{d:02}"))
            })
            .collect();
        let times = (0..DAY)
            .map(|m| InlineText::new(format_args!("{:02}:{:02}", m / 60, m % 60)))
            .collect();
        let histogram = (0..24)
            .map(|h| Bar::new(events_in_hour(h) as u64, format!("{h:02}  ")))
            .collect();
        Self {
            dates,
            times,
            histogram,
        }
    }
}
impl CellSource for Events {
    fn row_count(&self) -> usize {
        TOTAL
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        use CellValue::*;
        match column {
            1 => Integer(row as i64 + 1),
            2 => {
                let day = minute_at(row) / DAY;
                Date(day as i64 + 1, self.dates[day].as_str())
            }
            TIME => {
                let m = minute_at(row);
                Date(m as i64, self.times[m % DAY].as_str())
            }
            4 => Text(["#support", "#ops", "#releases", "#design", "#platform"][row % 5]),
            5 => Text(
                [
                    "message",
                    "reply",
                    "reaction",
                    "attachment",
                    "join",
                    "update",
                    "thread",
                ][row % 7],
            ),
            6 => Integer((row as u64 * 53 % 10_000) as i64 + 1),
            7 => Integer((row as u64 * 379 % 5_000) as i64 + 25),
            _ => Empty,
        }
    }
    fn style(&self, _: usize, column: u64) -> Style {
        if column == 4 { ACCENT } else { Style::new() }
    }
}

#[derive(Clone, Copy)]
struct Panes {
    range: Rect,
    table: Rect,
    chart: Rect,
    help: Rect,
}

pub(crate) struct Archive {
    events: Events,
    model: TableModel,
    marks: RowRanges,
    range: DateRangeState,
    editing: bool,
    size: Size,
    top: usize,
    left: usize,
}

impl Archive {
    pub(crate) fn new(size: Size) -> Self {
        let events = Events::new();
        let mut model = TableModel::new(
            &events,
            [
                Column::new(1, "Event", 12),
                Column::new(2, "Date", 11),
                Column::new(TIME, "Time", 7),
                Column::new(4, "Channel", 13),
                Column::new(5, "Activity", 13),
                Column::new(6, "Member", 10),
                Column::new(7, "Bytes", 8),
            ],
        )
        .unwrap();
        model.select(&events, 0, 0, false);
        let months = [
            CalendarMonth::new(2028, 2, 29, 2, 1),
            CalendarMonth::new(2028, 3, 31, 3, 30),
        ];
        let mut range = DateRangeState::new(months, 1..=DAYS as i64).unwrap();
        assert!(range.set_times(0, 1439, 1));
        Self {
            marks: RowRanges::with_capacity(&events, 64),
            events,
            model,
            range,
            editing: false,
            size,
            top: 0,
            left: 0,
        }
    }

    fn panes(&self, size: Size) -> Panes {
        let w = size.width;
        let h = size.height;
        let range = Rect::new(0, 1, w, DateRangePicker::new(&self.range).height(w));
        let y = range.bottom() + 1;
        let side = if w >= 120 && h >= 33 {
            (w - 84).min(67)
        } else {
            0
        };
        let table = Rect::new(0, y, w - side, h.saturating_sub(y + 1));
        let chart = Rect::new(w - side, y, side, table.height.min(27));
        Panes {
            range,
            table,
            chart,
            help: Rect::new(0, h.saturating_sub(1), w, 1),
        }
    }

    fn marked(&self) -> CheckState {
        self.marks
            .row_check(&self.events, &self.model, RowScope::Results)
            .unwrap()
    }
    fn toggle_results(&mut self) {
        let select = self.marked() != CheckState::Checked;
        self.marks
            .set_rows(&self.events, &self.model, RowScope::Results, select);
    }

    fn table(&self) -> VirtualTable<'_> {
        VirtualTable::new(&self.events, &self.model)
            .offsets(self.top, self.left)
            .row_ranges(&self.marks)
            .gutter(self.marked())
            .style(TableStyle {
                header: STRONG,
                ..TableStyle::default()
            })
    }

    // Only commit a new query on confirmation. The editor can move over
    // thousands of matching records without touching the view's row model.
    fn reproject(&mut self) {
        let range = self.range.committed();
        let (lo, hi) = range.times.unwrap_or((0, 1439));
        let stamp = |d: i64, m: u16| CellValue::Date((d - 1) * DAY as i64 + i64::from(m), "");
        let bounds = SortKey::new(TIME, SortDirection::Ascending).sorted_rows(
            &self.events,
            stamp(range.start, lo),
            stamp(range.end, hi),
        );
        self.model.project_window(
            &self.events,
            bounds,
            TableQuery::default(),
            SearchMode::Substring,
        );
        if self.model.active().is_none() {
            self.model.select(&self.events, 0, 0, false);
        }
        self.top = 0;
    }

    fn hour(&mut self, hour: Option<u16>) {
        let Some((row, _)) = self.model.active() else {
            return;
        };
        let Some(record) = self.model.source_row(row) else {
            return;
        };
        let stamp = minute_at(record);
        let day = (stamp / DAY) as i64 + 1;
        let min = hour.unwrap_or((stamp % DAY / 60) as u16) * 60;
        self.range.set(
            DateRangeValue {
                start: day,
                end: day,
                times: Some((min, min + 59)),
            },
            1,
        );
    }

    fn histogram(&self) -> BarChart<'_> {
        BarChart::from_slice(&self.events.histogram)
            .direction(BarChartDirection::Horizontal)
            .bar_width(1)
            .bar_gap(0)
            .bar_style(ACCENT)
            .block(
                Block::bordered()
                    .title_str(" Events by hour / selected day ")
                    .bottom_title_str(" Click a bar to filter "),
            )
    }

    fn click(&mut self, pos: Position, panes: Panes) {
        let picker = DateRangePicker::new(&self.range).focused(self.editing);
        if let Some(hit) = picker.hit(panes.range, Rect::from_size(self.size), pos) {
            self.editing = true;
            self.range.choose(hit);
            return;
        }
        if self.range.cancel() {
            return;
        }
        self.editing = false;
        if let Some(hit) = self.histogram().hit_test(panes.chart, pos) {
            self.hour(Some(hit.index() as u16));
            return;
        }
        match self.table().target(panes.table, pos) {
            Some(TableTarget::Row(id)) => {
                self.marks.toggle(&self.events, id);
            }
            Some(TableTarget::All) => self.toggle_results(),
            Some(TableTarget::Data(TableHit::Cell(cell))) => {
                if let (Some(i), Some(j)) = (
                    self.model.position(&self.events, cell.row),
                    self.model.columns.position(cell.column),
                ) {
                    self.model.select(&self.events, i, j, false);
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent, panes: Panes) {
        use KeyCode::*;
        if self.editing {
            if !self.range.key(k) && matches!(k.code, Esc | Tab | BackTab) {
                self.editing = false;
            }
            return;
        }
        let page = isize::try_from(panes.table.height.saturating_sub(1))
            .unwrap_or(1)
            .max(1);
        let (dy, dx) = match k.code {
            Char('a') => {
                self.toggle_results();
                return;
            }
            Char(' ') => {
                if let Some(cell) = self.model.selection() {
                    self.marks.toggle(&self.events, cell.active.row);
                }
                return;
            }
            Char('f') | Tab => {
                self.editing = true;
                self.range.open(DateRangeField::Start);
                return;
            }
            Char('r') => {
                self.range.set(
                    DateRangeValue {
                        start: 1,
                        end: DAYS as i64,
                        times: Some((0, 1439)),
                    },
                    1,
                );
                return;
            }
            Char('h') => {
                self.hour(None);
                return;
            }
            Up => (-1, 0),
            Down => (1, 0),
            Left => (0, -1),
            Right => (0, 1),
            PageUp => (-page, 0),
            PageDown => (page, 0),
            Home => (isize::MIN, 0),
            End => (isize::MAX, 0),
            _ => return,
        };
        self.model.step(&self.events, dy, dx, false);
    }
}

impl App for Archive {
    type Message = Event;
    fn on_event(&self, event: Event) -> Option<Event> {
        match event {
            Event::Key(k) if k.is_press() => Some(event),
            Event::Resize(_) | Event::Mouse(_) => Some(event),
            _ => None,
        }
    }
    fn update(&mut self, event: Event) -> Cmd<Event> {
        let old = self.range.committed();
        let panes = self.panes(self.size);
        match event {
            Event::Key(k) if k.code == KeyCode::Char('q') => return Cmd::quit(),
            Event::Key(k) => self.key(k, panes),
            Event::Resize(size) => self.size = size,
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => self.click(mouse.position, panes),
                MouseEventKind::ScrollUp => self.key(KeyCode::Up.into(), panes),
                MouseEventKind::ScrollDown => self.key(KeyCode::Down.into(), panes),
                _ => return Cmd::none(),
            },
            _ => return Cmd::none(),
        }
        if self.range.committed() != old {
            self.reproject();
        }
        if let Some((top, left)) = self.table().reveal(self.panes(self.size).table) {
            self.top = top;
            self.left = left;
        }
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        let size = frame.area().size();
        let p = self.panes(size);
        let record = self.model.selection().map_or(0, |r| r.active.row + 1);
        let pending = if self.range.value() != self.range.committed() {
            "   Preview"
        } else {
            ""
        };
        frame.buffer_mut().set_fmt(
            (0, 0).into(),
            size.width,
            format_args!(
                "ACTIVITY    {} matches    Event {} / {}    {} marked{pending}",
                self.model.len(),
                record,
                TOTAL,
                self.marks.len()
            ),
            STRONG,
        );
        frame.render_widget(self.table(), p.table);
        if !p.chart.is_empty() {
            frame.render_widget(self.histogram(), p.chart);
        }
        let tips = if self.editing {
            "Arrows  Adjust   PgUp/Dn  Page   Tab  Next   Enter  Apply   Esc  Cancel or leave   q  Quit"
        } else {
            "f  Dates   h  Hour   r  Reset dates   Space  Mark   a  All matches   q  Quit"
        };
        frame.render_widget(tips, p.help);
        frame.render_widget(
            DateRangePicker::new(&self.range)
                .focused(self.editing)
                .range_style(ACCENT.add_modifier(Modifier::UNDERLINED)),
            p.range,
        );
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    rstui::run(Archive::new(size))?;
    Ok(())
}

#[test]
fn preview_queries_only_on_confirmation_and_cancel_preserves_the_row() {
    let mut h = Harness::new(Archive::new(Size::new(400, 120)), 400, 120);
    let press = |key: KeyCode| Event::Key(key.into());
    h.handle(press(KeyCode::End));
    let id = h.app().model.selection().unwrap().active.row;
    assert_eq!(id, TOTAL as u64 - 1);
    h.handle(KeyEvent::char('f').into());
    h.handle(press(KeyCode::Right));
    assert_eq!(h.app().model.len(), TOTAL);
    h.handle(press(KeyCode::Esc));
    assert_eq!(h.app().model.selection().unwrap().active.row, id);
    h.handle(press(KeyCode::PageDown));
    h.handle(press(KeyCode::Enter));
    assert_eq!(h.app().model.len(), 31 * 12 * PAIR);
    assert_eq!(h.app().model.selection().unwrap().active.row, id);
    h.handle(press(KeyCode::Esc));
    h.handle(KeyEvent::char('h').into());
    assert_eq!(h.app().model.len(), events_in_hour(23));
    assert_eq!(h.app().model.selection().unwrap().active.row, id);
    h.handle(KeyEvent::char('r').into());
    assert_eq!(h.app().model.len(), TOTAL);
    assert_eq!(h.app().model.active(), Some((TOTAL - 1, 0)));
    assert!(h.app().model.order_is_implicit());
}

#[test]
fn hour_boundaries_are_sorted_and_clicks_isolate_the_expected_day() {
    for pair in 0..12 * DAYS {
        let row = pair * PAIR;
        let minute = pair * 120;
        let split = row + events_in_hour(pair * 2);
        for (r, want) in [
            (row, 0),
            (split - 1, 59),
            (split, 60),
            (row + PAIR - 1, 119),
        ] {
            assert_eq!(minute_at(r), minute + want);
        }
    }
    let mut app = Archive::new(Size::new(400, 120));
    let pane = app.panes(app.size);
    let chart = Block::bordered().inner(pane.chart);
    // The first hour is short. Clicking to its right leaves the log alone.
    let empty = MouseEvent::new(
        MouseEventKind::Down(MouseButton::Left),
        Position::new(chart.right() - 1, chart.y),
        KeyModifiers::NONE,
    );
    let _ = app.update(Event::Mouse(empty));
    assert_eq!(app.model.len(), TOTAL);
    let click = MouseEvent::new(
        MouseEventKind::Down(MouseButton::Left),
        Position::new(chart.x, chart.y + 12),
        KeyModifiers::NONE,
    );
    let _ = app.update(Event::Mouse(click));
    assert_eq!(
        app.range.committed(),
        DateRangeValue {
            start: 1,
            end: 1,
            times: Some((720, 779))
        }
    );
    assert_eq!(app.model.len(), events_in_hour(12));
    assert_eq!(app.model.source_row(0), Some(PAIR * 6));
}

#[test]
fn checkbox_clicks_and_shortcuts_keep_checks_outside_the_time_window() {
    let mut app = Archive::new(Size::new(400, 120));
    let table = app.panes(app.size).table;
    let click = |y| {
        Event::Mouse(MouseEvent::new(
            MouseEventKind::Down(MouseButton::Left),
            Position::new(table.x, table.y + y),
            KeyModifiers::NONE,
        ))
    };
    let _ = app.update(click(0));
    assert_eq!(app.marks.len(), TOTAL);
    assert_eq!(app.marked(), CheckState::Checked);
    let _ = app.update(click(2));
    assert_eq!(app.marks.len(), TOTAL - 1);
    assert_eq!(app.marks.ranges(), &[0..1, 2..TOTAL]);
    let _ = app.update(KeyEvent::char(' ').into());
    assert_eq!(app.marked(), CheckState::Mixed);
    let _ = app.update(KeyEvent::char('h').into());
    assert_eq!(app.marked(), CheckState::Mixed);
    let _ = app.update(KeyEvent::char('a').into());
    assert_eq!(app.marks.len(), TOTAL);
    assert_eq!(app.marks.ranges().len(), 1);
    let _ = app.update(KeyEvent::char('a').into());
    assert_eq!(app.marked(), CheckState::Unchecked);
    assert_eq!(app.marks.len(), TOTAL - events_in_hour(0));
    let _ = app.update(KeyEvent::char('r').into());
    assert_eq!(app.marked(), CheckState::Mixed);
    let _ = app.update(KeyEvent::char('a').into());
    assert_eq!(app.marks.len(), TOTAL);
}
