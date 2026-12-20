//! Linked rolling telemetry, sampled by terminal column. The input stream
//! keeps moving while you inspect an older section or compare a pinned value.

use rstui::{
    core::{Backend, format_inline},
    prelude::*,
    widgets::TableHit,
};
use std::{error::Error, time::Duration};

const CAPACITY: usize = 100_000;
const FEED: Style = Style::new().fg(Color::Cyan);
const TARGET: Style = Style::new().fg(Color::Yellow);

struct History {
    feed: TimeSeries,
    target: TimeSeries,
    next: u64,
}
impl History {
    fn append(&mut self, mut count: usize) {
        const BATCH: usize = 64;
        let mut loads = [PlotSample::new(0, 0., 0.); BATCH];
        let mut goals = loads;
        while count > 0 {
            let n = count.min(BATCH);
            for i in 0..n {
                let id = self.next;
                self.next += 1;
                let x = id as f64;
                let goal = 52. + 10. * (x / 5000.).sin();
                let y = if id % 19121 == 0 {
                    99.
                } else {
                    goal + 17. * (x / 1300.).sin() + 3. * (x / 180.).cos()
                };
                loads[i] = PlotSample::new(id, x, y.round());
                goals[i] = PlotSample::new(id, x, goal.round());
            }
            self.feed.push_batch(&loads[..n]).unwrap();
            self.target.push_batch(&goals[..n]).unwrap();
            count -= n;
        }
    }
}

impl CellSource for History {
    fn row_count(&self) -> usize {
        self.feed.len()
    }
    fn revision(&self) -> u64 {
        self.next
    }
    fn row_id(&self, row: usize) -> u64 {
        self.feed.get(row).unwrap().id
    }
    fn row_index(&self, id: u64) -> Option<usize> {
        self.feed.row(id)
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        match column {
            0 => CellValue::Integer(self.row_id(row) as i64),
            1 => CellValue::Integer(self.feed.get(row).unwrap().y as i64),
            2 => CellValue::Integer(self.target.get(row).unwrap().y as i64),
            _ => CellValue::Empty,
        }
    }
}

#[derive(Clone, Copy)]
struct Panels {
    plot: Rect,
    legend: Rect,
    table: Rect,
    status: Rect,
    help: Rect,
}
fn panels(size: Size) -> Panels {
    let w = size.width;
    let h = size.height.saturating_sub(2);
    let side = if w >= 76 { 34 } else { 0 };
    let lines = h.min(2);
    Panels {
        plot: Rect::new(0, 0, w - side, h),
        legend: Rect::new(w - side, 0, side, lines),
        table: Rect::new(w - side, lines, side, h - lines),
        status: Rect::new(0, h, w, 1),
        help: Rect::new(0, h + 1, w, 1),
    }
}

pub(crate) struct Monitor {
    data: History,
    focus: PlotCursor,
    feed: SampledLine,
    target: SampledLine,
    model: TableModel,
    size: Size,
    show: [bool; 2],
    legend: Option<usize>,
    paused: bool,
}
pub(crate) enum Msg {
    Input(Event),
    Tick,
}
impl Monitor {
    pub(crate) fn new(size: Size) -> Self {
        let cap = CAPACITY.try_into().unwrap();
        let mut data = History {
            feed: TimeSeries::new(cap),
            target: TimeSeries::new(cap),
            next: 0,
        };
        data.append(CAPACITY);
        let model = TableModel::new(
            &data,
            [
                Column::new(0, "Sample", 12),
                Column::new(1, "Load", 9),
                Column::new(2, "Goal", 9),
            ],
        )
        .unwrap();
        let mut app = Self {
            data,
            model,
            size,
            focus: PlotCursor::new(50_000.try_into().unwrap()),
            feed: SampledLine::new(size.width),
            target: SampledLine::new(size.width),
            show: [true; 2],
            legend: None,
            paused: false,
        };
        app.refresh();
        app
    }
    fn plot(&self) -> Plot<'static> {
        Plot::new(
            self.focus.scale(&self.data.feed).unwrap(),
            PlotScale::linear(0., 100.),
        )
    }
    fn table(&self, area: Rect) -> VirtualTable<'_> {
        let top = self
            .focus
            .row(&self.data.feed)
            .unwrap()
            .saturating_sub(usize::from(area.height) / 2);
        VirtualTable::new(&self.data, &self.model).offsets(top, 0)
    }
    pub(crate) fn ingest(&mut self) {
        self.data.append(64);
    }
    pub(crate) fn refresh(&mut self) {
        let data = &self.data;
        let rows = self.focus.window(&data.feed);
        let chart = self.plot().layout(panels(self.size).plot);
        self.feed
            .update_rows(&data.feed, rows.clone(), chart.x, chart.rect.width);
        self.target
            .update_rows(&data.target, rows, chart.x, chart.rect.width);
        self.model.project(data, TableQuery::default());
        if let Some(range) = self.focus.brush(&data.feed) {
            self.model.select(data, range.start, 0, false);
            self.model.select(data, range.end - 1, 2, true);
        } else {
            self.model
                .select(data, self.focus.row(&data.feed).unwrap(), 1, false);
        }
    }
    fn items<'a>(&self, load: &'a str, goal: &'a str) -> [LegendItem<'a>; 2] {
        [
            LegendItem::new(0, "Load", FEED)
                .value(load)
                .visible(self.show[0]),
            LegendItem::new(1, "Goal", TARGET)
                .symbol('·')
                .value(goal)
                .visible(self.show[1]),
        ]
    }
    fn legend_action(&mut self, action: LegendAction) {
        match action {
            LegendAction::Focus(i) => self.legend = Some(i),
            LegendAction::Toggle(i) => self.show[i as usize] ^= true,
            LegendAction::Isolate(i) => self.show = [i == 0, i == 1],
        }
    }
    fn click(&mut self, mouse: MouseEvent) {
        let p = mouse.position;
        let layout = panels(self.size);
        let drag = mouse.kind == MouseEventKind::Drag(MouseButton::Left);
        if !drag && mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        if let Some(action) = PlotLegend::new(&self.items("", "")).hit_test(layout.legend, p) {
            if !drag {
                self.legend_action(action);
            }
        } else if let Some(TableHit::Cell(cell)) = self.table(layout.table).hit(layout.table, p) {
            self.focus.select(&self.data.feed, cell.row, drag);
        } else {
            let plot = self.plot().layout(layout.plot);
            self.focus.point(&self.data.feed, plot, p, drag);
        }
    }
}

impl App for Monitor {
    type Message = Msg;
    fn tick_rate(&self) -> Option<Duration> {
        (!self.paused).then_some(Duration::from_millis(16))
    }
    fn on_tick(&self) -> Option<Msg> {
        Some(Msg::Tick)
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.is_press() => Some(Msg::Input(event)),
            Event::Mouse(_) | Event::Resize(_) => Some(Msg::Input(event)),
            _ => None,
        }
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Tick if !self.paused => self.ingest(),
            Msg::Input(Event::Resize(size)) => {
                self.size = size;
                if panels(size).legend.is_empty() {
                    self.legend = None;
                }
            }
            Msg::Input(Event::Key(key)) => match key.code {
                KeyCode::Char('q') => return Cmd::quit(),
                KeyCode::Char('p') => self.paused = !self.paused,
                KeyCode::Tab if !panels(self.size).legend.is_empty() => {
                    self.legend = if self.legend.is_some() { None } else { Some(0) }
                }
                _ if self.legend.is_some() => {
                    if let Some(action) = PlotLegend::new(&self.items("", ""))
                        .window(0, self.legend)
                        .key(key)
                    {
                        self.legend_action(action);
                    }
                }
                _ => {
                    self.focus.key(&self.data.feed, key);
                }
            },
            Msg::Input(Event::Mouse(m)) => self.click(m),
            _ => return Cmd::none(),
        }
        self.refresh();
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        if frame.area().height < 2 {
            return;
        }
        let layout = panels(frame.area().size());
        let layers = [
            PlotLayer::new(
                PlotMark::Area(self.feed.points(), 0.),
                Style::new().fg(Color::Blue),
            ),
            PlotLayer::new(PlotMark::Line(self.feed.points()), FEED),
            PlotLayer::new(PlotMark::Line(self.target.points()), TARGET).symbol('·'),
        ];
        let plot = self.plot();
        let area = plot.layout(layout.plot);
        let visible = layers
            .into_iter()
            .zip([self.show[0], self.show[0], self.show[1]])
            .filter_map(|(layer, show)| show.then_some(layer));
        plot.render_layers(layout.plot, frame.buffer_mut(), visible);
        self.focus.paint(
            &self.data.feed,
            area,
            frame.buffer_mut(),
            CrosshairStyle::default(),
        );
        let i = self.focus.row(&self.data.feed).unwrap();
        let current = self.data.feed.get(i).unwrap();
        let goal = self.data.target.get(i).unwrap();
        let load = format_inline!("{:.0}%", current.y);
        let target = format_inline!("{:.0}%", goal.y);
        let legend = self.items(&load, &target);
        frame.render_widget(
            PlotLegend::new(&legend).window(0, self.legend),
            layout.legend,
        );
        if !layout.table.is_empty() {
            frame.render_widget(self.table(layout.table), layout.table);
        }
        let state = if self.paused {
            "Paused"
        } else if self.focus.following() {
            "Live"
        } else {
            "Inspecting"
        };
        let pin = self.focus.pinned(&self.data.feed);
        let extra = if let Some(pin) = pin {
            format_inline!(
                "   Pin #{}  {:.0}%   Δ {:+.0}",
                pin.id,
                pin.y,
                current.y - pin.y
            )
        } else if let Some(span) = self.focus.brush(&self.data.feed) {
            format_inline!("   {} selected", span.len())
        } else {
            format_inline!("")
        };
        let status = format_inline!(
            "{}   #{}   Load {}   Goal {}   {} rows",
            state,
            current.id,
            load.as_str(),
            target.as_str(),
            self.focus.window(&self.data.feed).len()
        );
        frame.render_widget(status.as_str(), layout.status);
        let offset = status.len().min(usize::from(layout.status.width)) as u16;
        frame.render_widget(
            extra.as_str(),
            Rect::new(offset, layout.status.y, layout.status.width - offset, 1),
        );
        let help = if self.legend.is_some() {
            "Legend   ↑ ↓ move   Space toggle   Enter isolate   Tab chart   q quit"
        } else {
            "← → inspect   Shift+arrows select   Enter zoom   +/- scale   Space pin   End live   Tab legend   p pause   q quit"
        };
        frame.render_widget(help, layout.help);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    rstui::run(Monitor::new(size))?;
    Ok(())
}

#[test]
fn pinned_history_keeps_its_sample_and_table_key_as_live_data_arrives() {
    let mut h = Harness::new(Monitor::new(Size::new(400, 120)), 400, 120);
    let arrow = |code| KeyEvent::from_code(code).into();
    h.handle(arrow(KeyCode::PageUp));
    h.handle(KeyEvent::char(' ').into());
    let selected = h.app().focus.selected(&h.app().data.feed).unwrap();
    let before = h.app().feed.ids().to_vec();
    for _ in 0..25 {
        h.tick();
    }
    let app = h.app();
    assert_eq!(app.focus.pinned(&app.data.feed), Some(selected));
    assert_eq!(app.focus.selected(&app.data.feed), Some(selected));
    assert_eq!(app.model.selection().unwrap().active.row, selected.id);
    // Newer measurements evicted the oldest 1,600 samples. The retained
    // cursor identity stays fixed through that movement.
    assert_ne!(app.feed.ids(), before);
    assert!(h.snapshot().contains("Inspecting"));
    h.handle(arrow(KeyCode::End));
    assert_eq!(h.app().model.selection().unwrap().active.row, 101_599);
    h.handle(arrow(KeyCode::Tab));
    h.handle(KeyEvent::char(' ').into());
    assert!(!h.app().show[0]);
    h.resize(1, 1);
    h.resize(400, 120);
    assert_eq!(h.app().legend, None);
    let p = panels(h.app().size).table;
    h.handle(
        MouseEvent::new(
            MouseEventKind::Down(MouseButton::Left),
            Position::new(p.x + 2, p.y + 1),
            KeyModifiers::NONE,
        )
        .into(),
    );
    assert!(!h.app().focus.following());
}
