//! Explore service dependencies, drag and pin nodes, or compare nearest-site regions.
use rstui::{
    core::{Backend, format_inline},
    prelude::*,
};
use std::{error::Error, time::Duration};

const COUNT: usize = 128;
pub(crate) struct Network {
    size: Size,
    layout: ForceLayout,
    mesh: PlotMesh,
    show_cells: bool,
    current: u64,
    dragged: Option<u64>,
    remaining: usize,
}

pub(crate) enum Msg {
    Tick,
    Input(Event),
}

fn chart() -> Plot<'static> {
    let unit = PlotScale::linear(0., 1.);
    Plot::new(unit, unit).axes(false)
}
fn panels(size: Size) -> [Rect; 3] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(Rect::from_size(size))
}

impl Network {
    pub(crate) fn new(size: Size) -> Self {
        let nodes = (0..COUNT).map(|i| ForceLayout::seed(i as u64, i, COUNT));
        // Eight services form a ring. Give each a group of consumers.
        let services = (0..8).map(|i| (i, (i + 1) % 8));
        let clients = (8..COUNT as u64).map(|i| (i % 8, i));
        let layout = ForceLayout::new(nodes, services.chain(clients)).unwrap();
        Self {
            size,
            layout,
            mesh: PlotMesh::default(),
            show_cells: false,
            current: 0,
            dragged: None,
            remaining: 240,
        }
    }
    fn refresh(&mut self) {
        if self.show_cells {
            self.mesh
                .prepare(chart().layout(panels(self.size)[1]), self.layout.dots());
        }
    }
    pub(crate) fn pin(&mut self, x: f64, y: f64) {
        self.layout
            .pin(self.current, x.clamp(0., 1.), y.clamp(0., 1.));
        if self.remaining > 0 {
            self.remaining = 240;
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        let p = mouse.position;
        let area = chart().layout(panels(self.size)[1]);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.dragged = None;
                if !area.rect.contains(p) {
                    return;
                }
                let selected = if self.show_cells {
                    self.mesh.nearest(p)
                } else {
                    self.layout
                        .dots()
                        .filter_map(|n| {
                            let q = area.position(n.x, n.y)?;
                            let dx = q.x.abs_diff(p.x);
                            let dy = q.y.abs_diff(p.y);
                            (dx <= 2 && dy <= 1).then(|| (dx * dx + 4 * dy * dy, n.id))
                        })
                        .min()
                        .map(|(_, id)| id)
                };
                if let Some(id) = selected {
                    self.current = id;
                    self.dragged = Some(id);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragged == Some(self.current) => {
                if let Some((x, y)) = area.value_at(p) {
                    self.pin(x, y);
                }
            }
            _ => self.dragged = None,
        }
    }
}

impl App for Network {
    type Message = Msg;
    fn tick_rate(&self) -> Option<Duration> {
        (self.remaining > 0).then_some(Duration::from_millis(16))
    }
    fn on_tick(&self) -> Option<Msg> {
        Some(Msg::Tick)
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.is_press() => Some(Msg::Input(event)),
            Event::Resize(_) | Event::Mouse(_) => Some(Msg::Input(event)),
            _ => None,
        }
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        match msg {
            Msg::Tick if self.remaining > 0 => {
                self.remaining -= 1;
                if self.layout.step() < 1e-5 {
                    self.remaining = 0;
                }
            }
            Msg::Input(Event::Resize(size)) => {
                self.size = size;
                self.dragged = None;
            }
            Msg::Input(Event::Mouse(mouse)) => self.mouse(mouse),
            Msg::Input(Event::Key(k)) => {
                self.dragged = None;
                let (x, y) = self.layout.position(self.current).unwrap();
                let a = panels(self.size)[1];
                let dx = 1. / f64::from(a.width.saturating_sub(1).max(1));
                let dy = 1. / f64::from(a.height.saturating_sub(1).max(1));
                match k.code {
                    KeyCode::Char('q') => return Cmd::quit(),
                    KeyCode::Char(' ') => self.remaining = if self.remaining > 0 { 0 } else { 240 },
                    KeyCode::Char('v') => self.show_cells = !self.show_cells,
                    KeyCode::Char('r') => {
                        self.layout.release(self.current);
                        self.remaining = 240;
                    }
                    KeyCode::Tab => self.current = (self.current + 1) % COUNT as u64,
                    KeyCode::BackTab => {
                        self.current = (self.current + COUNT as u64 - 1) % COUNT as u64
                    }
                    KeyCode::Left => self.pin(x - dx, y),
                    KeyCode::Right => self.pin(x + dx, y),
                    KeyCode::Up => self.pin(x, y + dy),
                    KeyCode::Down => self.pin(x, y - dy),
                    _ => return Cmd::none(),
                }
            }
            _ => return Cmd::none(),
        }
        self.refresh();
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let [header, body, help] = panels(frame.area().size());
        let running = if self.remaining > 0 {
            "running"
        } else {
            "paused"
        };
        let role = if self.current < 8 {
            "service"
        } else {
            "client"
        };
        let lock = if self.layout.is_pinned(self.current) {
            "pinned"
        } else {
            "free"
        };
        let status = format_inline!(
            "Dependencies   {} #{}   {}   {}   {} nodes",
            role,
            self.current,
            lock,
            running,
            COUNT
        );
        frame.render_widget(status.as_str(), header);
        let points = self.layout.points();
        let chosen = &points[self.current as usize..][..1];
        let layers = [
            PlotLayer::new(
                PlotMark::Voronoi(&self.mesh),
                Style::new().fg(Color::DarkGray),
            )
            .symbol('·'),
            PlotLayer::new(
                PlotMark::Segments(self.layout.segments()),
                Style::new().fg(Color::Blue),
            ),
            PlotLayer::new(PlotMark::Points(&points[8..]), Style::new().fg(Color::Cyan))
                .symbol('•'),
            PlotLayer::new(
                PlotMark::Points(&points[..8]),
                Style::new().fg(Color::Yellow),
            )
            .symbol('◆'),
            PlotLayer::new(
                PlotMark::Points(chosen),
                Style::new().fg(Color::White).bg(Color::Red),
            )
            .symbol('@'),
        ];
        frame.render_widget(
            chart().layers(&layers[usize::from(!self.show_cells)..]),
            body,
        );
        frame.render_widget(
            "Tab select   Drag or arrows pin   r release   v regions   Space pause/run   q quit",
            help,
        );
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    rstui::run(Network::new(size))?;
    Ok(())
}

#[test]
fn pin_drag_release_step_and_resize() {
    let size = Size::new(400, 120);
    let mut h = Harness::new(Network::new(size), size.width, size.height);
    let key = |k| KeyEvent::from_code(k).into();
    let mouse = |action, p| MouseEvent::new(action, p, KeyModifiers::NONE).into();
    h.handle(KeyEvent::char(' ').into());
    assert!(h.app().tick_rate().is_none());
    let before = h.app().layout.position(0).unwrap();
    h.handle(key(KeyCode::Right));
    assert!(h.app().layout.position(0).unwrap().0 > before.0);
    assert!(h.snapshot().contains("pinned"));
    h.handle(KeyEvent::char('v').into());
    let p = Position::new(74, 79);
    let selected = h.app().mesh.nearest(p).unwrap();
    h.handle(mouse(MouseEventKind::Down(MouseButton::Left), p));
    assert_eq!(h.app().current, selected);
    let q = Position::new(200, 60);
    h.handle(mouse(MouseEventKind::Drag(MouseButton::Left), q));
    assert_eq!(
        h.app().layout.position(selected),
        chart().layout(panels(size)[1]).value_at(q)
    );
    h.handle(KeyEvent::char('r').into());
    assert!(!h.app().layout.is_pinned(selected));
    assert!(h.app().tick_rate().is_some());
    h.tick();
    h.handle(key(KeyCode::Tab));
    assert_eq!(h.app().current, (selected + 1) % COUNT as u64);
    h.resize(1, 1);
    assert!(h.app().mesh.is_empty());
    h.resize(400, 120);
    assert!(!h.app().mesh.is_empty());
}
