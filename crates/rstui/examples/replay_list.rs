//! Replay a measured, pinned and reversible list against a scalar model.
//! Run `cargo run --release -p rstui --example replay_list -- 42 2000`.
//! The optional arguments are the seed and number of steps.

use rstui::{
    prelude::*,
    runtime::differential::{
        Difference, Divergence, Step, compare_hits, minimize, replay_with, sample,
    },
};

const ROWS: usize = 43;
const START: Size = Size::new(42, 10);

struct History<const FAST: bool> {
    heights: [usize; ROWS],
    axis: VirtualAxis,
    offset: usize,
    selected: Option<usize>,
    reversed: bool,
    pinned: bool,
    size: Size,
    edits: usize,
}

impl<const FAST: bool> History<FAST> {
    fn new() -> Self {
        let heights = std::array::from_fn(|i| i % 3 + 1);
        Self {
            heights,
            axis: VirtualAxis::measured(heights),
            offset: 0,
            selected: None,
            reversed: false,
            pinned: false,
            size: START,
            edits: 0,
        }
    }

    fn viewport(&self) -> Rect {
        Rect::new(0, 0, self.size.width, self.size.height).inner(Margin::new(1, 1))
    }

    // Walk every height without using the virtual axis or its clipping math.
    fn reference_row(&self, y: u16) -> Option<(usize, usize)> {
        let rect = self.viewport();
        let h = usize::from(rect.height);
        let total: usize = self.heights.iter().sum();
        let cell = usize::from(y - rect.top());
        let cell = if self.reversed { h - 1 - cell } else { cell };
        let mut logical = if total <= h || (self.pinned && cell < self.heights[0]) {
            cell
        } else if self.pinned && cell + self.heights[ROWS - 1] >= h {
            total - h + cell
        } else {
            cell + self.offset.min(total - h)
        };
        for (id, &height) in self.heights.iter().enumerate() {
            if logical < height {
                return Some((
                    id,
                    if self.reversed {
                        height - 1 - logical
                    } else {
                        logical
                    },
                ));
            }
            logical -= height;
        }
        None
    }

    fn list(&self) -> VirtualList<'_, impl FnMut(Placement, Rect, &mut Buffer) + '_> {
        let n = usize::from(self.pinned);
        let list = VirtualList::new(&self.axis, |row, rect, buf| {
            for y in rect.top()..rect.bottom() {
                let line = row.skipped + usize::from(y - rect.top());
                self.paint_line(buf, rect, y, row.index, line);
            }
        })
        .offset(self.offset)
        .pinned(n, n);
        if self.reversed { list.reversed() } else { list }
    }

    fn target(&self, at: Position) -> Option<usize> {
        let area = self.viewport();
        if FAST {
            self.list().hit_test(area, at)
        } else if area.contains(at) {
            self.reference_row(at.y).map(|r| r.0)
        } else {
            None
        }
    }

    fn paint_line(&self, buf: &mut Buffer, rect: Rect, y: u16, id: usize, line: usize) {
        let label = ["α", "β", "γ", "δ"][line];
        let mut style = Style::new().fg(if id % 2 == 0 {
            Color::Cyan
        } else {
            Color::Green
        });
        if self.selected == Some(id) {
            style = style.bg(Color::Blue);
        }
        buf.set_fmt(
            Position::new(rect.x, y),
            rect.width,
            format_args!("{label}  channel {id:02}"),
            style,
        );
    }
}

enum Change {
    Input(Event),
    Measure,
}

impl<const FAST: bool> App for History<FAST> {
    type Message = Change;
    fn on_tick(&self) -> Option<Change> {
        Some(Change::Measure)
    }
    fn on_event(&self, ev: Event) -> Option<Change> {
        Some(Change::Input(ev))
    }
    fn update(&mut self, change: Change) -> Cmd<Change> {
        match change {
            Change::Measure => {
                let i = self.edits * 17 % ROWS;
                let height = self.heights[i] % 4 + 1;
                self.heights[i] = height;
                if FAST {
                    self.axis.measure(i, height);
                }
                self.edits += 1;
            }
            Change::Input(Event::Resize(size)) => self.size = size,
            Change::Input(Event::Mouse(mouse)) => self.selected = self.target(mouse.position),
            Change::Input(Event::Key(k)) => match k.code {
                KeyCode::Down => self.offset = self.offset.saturating_add(3),
                KeyCode::Up => self.offset = self.offset.saturating_sub(2),
                KeyCode::End => self.offset = usize::MAX,
                KeyCode::Home => self.offset = 0,
                KeyCode::Char('r') => self.reversed = !self.reversed,
                KeyCode::Char('p') => self.pinned = !self.pinned,
                _ => {}
            },
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let rect = self.viewport();
        if FAST {
            frame.render_widget(self.list(), rect);
        } else {
            for y in rect.top()..rect.bottom() {
                if let Some((id, line)) = self.reference_row(y) {
                    self.paint_line(frame.buffer_mut(), rect, y, id, line);
                }
            }
        }
    }
}

fn check(steps: &[Step]) -> Result<(), Divergence> {
    let mut reference = Harness::new(History::<false>::new(), START.width, START.height);
    let mut actual = Harness::new(History::<true>::new(), START.width, START.height);
    replay_with(
        &mut reference,
        &mut actual,
        steps,
        |a, b, event| {
            event.apply(a);
            event.apply(b);
        },
        |a, b| {
            if a.app().selected != b.app().selected {
                return Err(Difference::Check("selected row"));
            }
            compare_hits(
                a.backend().buffer().area(),
                |p| a.app().target(p),
                |p| b.app().target(p),
            )
        },
    )
}

fn run(seed: u64, n: usize) {
    let cases = [
        Step::key(KeyCode::Down),
        Step::key(KeyCode::Down),
        Step::key(KeyCode::Up),
        Step::key(KeyCode::End),
        Step::key(KeyCode::Home),
        Step::key(KeyCode::Char('p')),
        Step::key(KeyCode::Char('r')),
        Step::resize(0, 0),
        Step::resize(3, 3),
        Step::resize(22, 6),
        Step::resize(42, 10),
        Step::resize(30, 15),
        Step::resize(60, 40),
        Step::Tick,
        Step::Tick,
        Step::Input(Event::Mouse(MouseEvent::new(
            MouseEventKind::Down(MouseButton::Left),
            Position::new(2, 2),
            KeyModifiers::NONE,
        ))),
    ];
    let trace: Vec<_> = sample(seed, &cases).take(n).cloned().collect();
    if let Err(err) = check(&trace) {
        let reduced = minimize(&trace[..err.after], |steps| {
            check(steps).is_err_and(|e| e.difference == err.difference)
        });
        panic!("seed {seed}, {err}, reproducer {reduced:?}");
    }
}
fn main() {
    let mut args = std::env::args().skip(1);
    let seed = args
        .next()
        .map(|s| s.parse().expect("numeric seed"))
        .unwrap_or(42);
    let n = args
        .next()
        .map(|s| s.parse().expect("step count"))
        .unwrap_or(2000);
    run(seed, n);
    println!("Matched {n} steps with seed {seed}, including hit targets");
}
#[test]
fn measured_rows_and_clicks_agree() {
    for seed in [0, 42, u64::MAX] {
        run(seed, 250);
    }
}
