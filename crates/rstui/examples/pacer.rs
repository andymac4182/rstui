//! Three independent debounced searches. Change a query while its worker is
//! busy and the obsolete reply will recycle its buffer without replacing hits.

use rstui::{
    core::{InlineText, format_inline},
    prelude::*,
};
use std::{
    num::NonZeroUsize,
    sync::Arc,
    time::{Duration, Instant},
};

struct Search {
    name: &'static str,
    text: TextEdit,
    labels: Arc<[String]>,
    hits: Vec<usize>,
    spare: Vec<usize>,
    top: usize,
}
impl Search {
    fn new(name: &'static str, prefix: &str) -> Self {
        const ROWS: usize = 10_000;
        Self {
            name,
            text: TextEdit::from_value(String::with_capacity(128)),
            labels: (0..ROWS).map(|i| format!("{prefix}-{i:04}")).collect(),
            hits: (0..ROWS).collect(),
            spare: Vec::with_capacity(ROWS),
            top: 0,
        }
    }
    fn paint(&self, frame: &mut Frame<'_>, area: Rect, focus: bool) {
        let title = format_inline!(" {}   {} matches ", self.name, self.hits.len());
        let block = Block::bordered().title_str(title.as_str());
        let mut body = block.inner(area);
        frame.render_widget(block, area);
        if body.height == 0 {
            return;
        }
        frame.render_widget(
            Input::new(&self.text)
                .focused(focus)
                .focus_style(Style::new().reversed())
                .placeholder("Filter …"),
            Rect::new(body.x, body.y, body.width, 1),
        );
        body.y += 1;
        body.height -= 1;
        if self.hits.is_empty() {
            frame.render_widget("No matches", body);
            return;
        }
        let axis = VirtualAxis::uniform(self.hits.len(), 1);
        frame.render_widget(
            VirtualList::new(&axis, |row, rect, buf| {
                self.labels[self.hits[row.index]].as_str().render(rect, buf);
            })
            .offset(self.top),
            body,
        );
    }
}

struct Directory {
    columns: [Search; 3],
    selected: usize,
    jobs: Pacer<usize, InlineText<128>>,
    paused: bool,
}
enum Msg {
    Key(KeyCode),
    Wake,
    Done(WorkTicket, usize, Vec<usize>),
}
impl Directory {
    fn new() -> Self {
        Self {
            columns: [
                Search::new("Channels", "#room"),
                Search::new("People", "@person"),
                Search::new("Projects", "project"),
            ],
            selected: 0,
            paused: false,
            jobs: Pacer::new(
                NonZeroUsize::new(3).unwrap(),
                Pace::Debounce(Duration::from_millis(120)),
            )
            .max_wait(Duration::from_millis(350))
            .concurrency(NonZeroUsize::new(2).unwrap()),
        }
    }
    fn ready(&mut self, now: Instant) -> Cmd<Msg> {
        Cmd::batch(std::iter::from_fn(|| {
            let job = self.jobs.poll(now)?;
            let search = &mut self.columns[*job.key()];
            let labels = search.labels.clone();
            let mut hits = std::mem::take(&mut search.spare);
            Some(job.command(
                move |_, text| {
                    hits.clear();
                    hits.extend(
                        labels
                            .iter()
                            .enumerate()
                            .filter_map(|(i, label)| label.contains(text.as_str()).then_some(i)),
                    );
                    hits
                },
                |job, hits| Msg::Done(job.ticket(), *job.key(), hits),
            ))
        }))
    }
}

impl App for Directory {
    type Message = Msg;
    fn tick_rate(&self) -> Option<Duration> {
        let now = Instant::now();
        self.jobs.deadline(now).map(|at| {
            at.saturating_duration_since(now)
                .max(Duration::from_millis(1))
        })
    }
    fn on_tick(&self) -> Option<Msg> {
        Some(Msg::Wake)
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        event.as_key_press().map(|key| Msg::Key(key.code))
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        use KeyCode::*;
        let now = Instant::now();
        match msg {
            Msg::Wake => {}
            Msg::Done(ticket, i, mut hits) => {
                let search = &mut self.columns[i];
                if self.jobs.finish(ticket) {
                    std::mem::swap(&mut search.hits, &mut hits);
                    search.top = 0;
                }
                search.spare = hits;
            }
            Msg::Key(Esc) => return Cmd::quit(),
            Msg::Key(Tab) => self.selected = (self.selected + 1) % self.columns.len(),
            Msg::Key(F(2)) => {
                self.paused = !self.paused;
                self.jobs.set_paused(self.paused);
            }
            Msg::Key(Enter) => {
                self.jobs.flush(&self.selected, now);
            }
            Msg::Key(key) => {
                let search = &mut self.columns[self.selected];
                let edit = &mut search.text;
                let changed = match key {
                    Left => {
                        edit.move_left();
                        false
                    }
                    Right => {
                        edit.move_right();
                        false
                    }
                    Up => {
                        search.top = search.top.saturating_sub(1);
                        false
                    }
                    Down => {
                        search.top = (search.top + 1).min(search.hits.len().saturating_sub(1));
                        false
                    }
                    Backspace => edit.delete_backward(),
                    Char(c) if !c.is_control() && edit.value().len() + c.len_utf8() <= 128 => {
                        edit.insert_char(c);
                        true
                    }
                    _ => false,
                };
                if changed {
                    // Exactly one key per column and one reserved slot per key.
                    self.jobs
                        .push(self.selected, format_inline!("{}", edit.value()), now)
                        .unwrap();
                }
            }
        }
        self.ready(now)
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.height < 3 {
            return;
        }
        let hint = if self.paused {
            "Paused   F2 resume   Esc quit"
        } else {
            "Search   Tab switch   ↑ ↓ scroll   Enter run   F2 pause   Esc quit"
        };
        frame.render_widget(hint, Rect::new(0, 0, area.width, 1));
        let width = area.width / 3;
        for (i, search) in self.columns.iter().enumerate() {
            let x = width * i as u16;
            let w = if i == 2 { area.width - x } else { width };
            search.paint(
                frame,
                Rect::new(x, 1, w, area.height - 2),
                i == self.selected,
            );
        }
        render_work_status(
            Rect::new(0, area.height - 1, area.width, 1),
            frame.buffer_mut(),
            self.jobs.stats(),
            Style::new(),
        );
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    rstui::run(Directory::new())?;
    Ok(())
}

#[test]
fn paused_searches_keep_only_the_latest_input_per_column() {
    use KeyCode::*;
    let mut app = Harness::new(Directory::new(), 400, 120);
    let press = |key| KeyEvent::new(key, KeyModifiers::NONE).into();
    for key in [
        F(2),
        Char('1'),
        Char('2'),
        Char('3'),
        Char('4'),
        Enter,
        Tab,
        Char('9'),
        Char('9'),
        Enter,
    ] {
        app.handle(press(key));
    }
    assert!(app.app().tick_rate().is_none());
    assert_eq!(app.app().jobs.stats().pending, 2);
    assert_eq!(app.app().jobs.stats().coalesced, 4);
    assert!(app.snapshot().contains("Paused"));
    app.handle(press(F(2)));
    assert_eq!(app.app().columns[0].hits, [1234]);
    assert!(
        app.app().columns[1]
            .hits
            .iter()
            .all(|idx| idx.to_string().contains("99"))
    );
    assert!(app.snapshot().contains("@person-0099"));
    assert_eq!(app.app().columns[2].hits.len(), 10_000);
    assert!(app.app().tick_rate().is_none());
    assert_eq!(app.app().jobs.stats().started, 2);
}
