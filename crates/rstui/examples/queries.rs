//! Inspect a local Cargo project. Resolve the project directory, load
//! README.md and Cargo.toml independently, then total their byte counts.

use rstui::{core::format_inline, prelude::*};
use std::{
    error::Error,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Directory,
    Readme,
    Manifest,
    Total,
}
use Key::{Directory, Manifest, Readme, Total};

enum Value {
    Root(Arc<Path>),
    File {
        text: String,
        bytes: usize,
        lines: usize,
    },
    Bytes(usize),
}

type Jobs = QueryGraph<Key, Value, std::io::Error>;
struct Project {
    root: Arc<Path>,
    jobs: Jobs,
    row: usize,
}

enum Msg {
    Key(KeyCode),
    Loaded(Reply<Key, Value, std::io::Error>),
}

fn load(root: &Path, name: &str) -> std::io::Result<Value> {
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut text = String::new();
    std::fs::File::open(root.join(name))?
        .take((LIMIT + 1) as u64)
        .read_to_string(&mut text)?;
    if text.len() > LIMIT {
        return Err(std::io::Error::other("File exceeds 4 MiB"));
    }
    let bytes = text.len();
    let lines = text.lines().count();
    text.retain(|ch| !ch.is_control() || ch == '\n');
    Ok(Value::File { text, bytes, lines })
}

impl Project {
    fn new(path: PathBuf) -> Self {
        let mut jobs = Jobs::new(
            CachePolicy::default(),
            [Directory, Readme, Manifest, Total],
            [
                (Directory, Readme),
                (Directory, Manifest),
                (Readme, Total),
                (Manifest, Total),
            ],
        )
        .unwrap();
        jobs.set_limit(2);
        Self {
            root: path.into(),
            jobs,
            row: 0,
        }
    }
    fn schedule(&mut self) -> Cmd<Msg> {
        let now = Instant::now();
        Cmd::batch(std::iter::from_fn(|| {
            let request = self.jobs.request(now)?;
            let command = match *request.key() {
                Directory => {
                    let root = self.root.clone();
                    request.perform(
                        move |_, _| {
                            let path = root.canonicalize()?;
                            if !path.is_dir() {
                                return Err(std::io::Error::other("Expected a project directory"));
                            }
                            Ok(Value::Root(path.into()))
                        },
                        Msg::Loaded,
                    )
                }
                Readme | Manifest => {
                    let Some(Value::Root(root)) = self.jobs.cache().read(&Directory, now).value
                    else {
                        unreachable!()
                    };
                    let root = root.clone();
                    request.perform(
                        move |key, _| {
                            load(
                                &root,
                                if *key == Readme {
                                    "README.md"
                                } else {
                                    "Cargo.toml"
                                },
                            )
                        },
                        Msg::Loaded,
                    )
                }
                Total => {
                    let sum = self
                        .jobs
                        .inputs(&Total)
                        .map(|key| match self.jobs.cache().read(key, now).value {
                            Some(Value::File { bytes, .. }) => *bytes,
                            _ => unreachable!(),
                        })
                        .sum();
                    Cmd::message(Msg::Loaded(request.finish(Ok(Value::Bytes(sum)))))
                }
            };
            Some(command)
        }))
    }
    fn rows(&self) -> usize {
        let now = Instant::now();
        [Readme, Manifest]
            .into_iter()
            .map(|key| match self.jobs.cache().read(&key, now).value {
                Some(Value::File { lines, .. }) => *lines,
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }
}

impl App for Project {
    type Message = Msg;
    fn init(&mut self) -> Cmd<Msg> {
        self.jobs.watch(&[Total], Instant::now()).unwrap();
        self.schedule()
    }
    fn on_event(&self, event: Event) -> Option<Msg> {
        event.as_key_press().map(|k| Msg::Key(k.code))
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        use KeyCode::*;
        match msg {
            Msg::Loaded(reply) => {
                self.jobs.apply(reply, Instant::now());
                self.row = self.row.min(self.rows().saturating_sub(1));
            }
            Msg::Key(Esc | Char('q')) => return Cmd::quit(),
            Msg::Key(Char('r') | Enter) => {
                self.jobs.invalidate(&Directory, Instant::now());
            }
            Msg::Key(Down) => self.row = (self.row + 1).min(self.rows().saturating_sub(1)),
            Msg::Key(Up) => self.row = self.row.saturating_sub(1),
            Msg::Key(Home) => self.row = 0,
            _ => return Cmd::none(),
        }
        self.schedule()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let now = Instant::now();
        let rect = frame.area();
        if rect.is_empty() {
            return;
        }
        let total = self.jobs.cache().read(&Total, now);
        let root = self.jobs.cache().read(&Directory, now);
        let summary = match total.value {
            Some(Value::Bytes(bytes)) if !total.stale => format_inline!("{} bytes", bytes),
            Some(Value::Bytes(bytes)) => format_inline!("Last total  {} bytes", bytes),
            _ => format_inline!("Waiting for files"),
        };
        let status = if root.error.is_some() {
            "Directory unavailable"
        } else {
            summary.as_str()
        };
        let title = format_inline!("{}    ↑ ↓ scroll    r retry    q quit", status);
        frame.render_widget(title.as_str(), Rect::new(0, 0, rect.width, 1));
        let mid = rect.width / 2;
        for (key, name, x, w) in [
            (Readme, " README.md ", 0, mid),
            (Manifest, " Cargo.toml ", mid, rect.width - mid),
        ] {
            let file = self.jobs.cache().read(&key, now);
            let text = match file.value {
                Some(Value::File { text, .. }) => text.as_str(),
                _ => "",
            };
            let pane = Rect::new(x, 1, w, rect.height - 1);
            let frame_box = Block::bordered().title_str(name);
            let area = frame_box.inner(pane);
            frame.render_widget(frame_box, pane);
            let detail = if root.error.is_some() {
                "Check project directory"
            } else if file.error.is_some() {
                "Cannot load file"
            } else {
                "Project file"
            };
            frame.render_widget(
                ResourceView::new(
                    rstui::phase(&file),
                    Paragraph::plain(text).scroll_rows(self.row),
                )
                .empty(text.is_empty().then_some("Empty file"))
                .retry("[r retry]")
                .detail(detail),
                area,
            );
        }
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    rstui::run(Project::new(path))?;
    Ok(())
}

#[test]
fn missing_input_retries_and_keeps_the_previous_value_after_a_failed_reload() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("README.md"), "hello").unwrap();
    let mut app = Harness::new(Project::new(p.into()), 400, 120);
    assert!(app.snapshot().contains("Cannot load file"));
    assert_eq!(app.app().jobs.step(&Total), Some(QueryStep::Waiting));
    std::fs::write(p.join("Cargo.toml"), "test").unwrap();
    app.handle(KeyEvent::char('r').into());
    assert!(app.snapshot().contains("9 bytes"));
    std::fs::write(p.join("README.md"), [0xff]).unwrap();
    app.handle(KeyEvent::char('r').into());
    let frame = app.snapshot();
    assert!(frame.contains("Using cached data"));
    assert!(frame.contains("hello"));
    assert!(frame.contains("Last total  9 bytes"));
}
