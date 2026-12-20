//! Run with a Markdown path, or use --session FILE to open a JSON snapshot.
//! Only --session writes to disk. External links are displayed without opening them.
use rstui::{core::Backend, prelude::*};
use std::{error::Error, ffi::OsString};

#[cfg(unix)]
#[global_allocator]
static ALLOCATOR: rstui_devtools::alloc::CountingAllocator =
    rstui_devtools::alloc::CountingAllocator::system();

const GUIDE: &str = "# Reading in rstui

Jump to [history](#history) or [saving a session](#saving-a-session).

## Navigation

Select a link with Tab and press Enter to follow it.
Click a heading in the outline or use [ and ] to move between sections.

## History

Use Left to return from a jump and Right to go forward.
Use the wheel or arrow keys to scroll without adding history entries.

## Saving a session

- [ ] Try clicking this checkbox.
- [x] Follow a footnote[^1].

Start the example with `--session FILE` to resume the same document across launches.
Press q to save and return to the shell.

[Return to the start](#reading-in-rstui)

[^1]: Press Left to go back.";

struct Reader {
    session: ReadingSession,
    doc: MarkdownDocument,
    rows: RowCache,
    cursor: DocumentCursor,
    size: Size,
    focus: Option<usize>,
}

fn panes(size: Size) -> (Rect, Rect, Rect) {
    let w = if size.width >= 76 {
        (size.width / 4).min(38)
    } else {
        0
    };
    let h = size.height.saturating_sub(1);
    (
        Rect::new(0, 0, w, h),
        Rect::new(w, 0, size.width - w, h),
        Rect::new(0, h, size.width, size.height.min(1)),
    )
}
impl Reader {
    fn new(session: ReadingSession, size: Size) -> Self {
        Self {
            doc: session.prepare(panes(size).1.width),
            rows: RowCache::with_size(panes(size).1.size()),
            cursor: session.cursor(),
            session,
            size,
            focus: None,
        }
    }
    fn row(&self) -> usize {
        self.cursor.row(&self.doc)
    }
    fn scroll(&mut self, delta: isize) {
        self.cursor
            .scroll(&self.doc, self.row().saturating_add_signed(delta));
        self.focus = None;
    }
    fn step(&mut self, forward: bool) {
        let sections = self.doc.headings();
        let row = self.row();
        let index = if forward {
            sections.partition_point(|h| h.row <= row)
        } else {
            sections.partition_point(|h| h.row < row).saturating_sub(1)
        };
        if let Some(h) = sections.get(index) {
            self.cursor.jump(&self.doc, h.row);
        }
        self.focus = None;
    }
    fn focus_next(&mut self, forward: bool) {
        let count = self.doc.links().len();
        if count == 0 {
            return;
        }
        let start = match self.focus {
            Some(i) if forward => i + 1,
            Some(i) => i,
            None => self.doc.first_link_at_or_after(self.row()).unwrap_or(count),
        };
        for n in 0..count {
            let i = if forward {
                (start + n) % count
            } else {
                (start + count - 1 - n) % count
            };
            if let Some(row) = self.doc.link_row(i) {
                self.focus = Some(i);
                if row < self.row()
                    || row
                        >= self
                            .row()
                            .saturating_add(usize::from(panes(self.size).1.height))
                {
                    self.cursor.scroll(&self.doc, row);
                }
                break;
            }
        }
    }
    fn activate(&mut self, index: usize) {
        if self
            .cursor
            .follow(&self.doc, self.doc.links()[index].href.as_ref())
        {
            self.focus = None;
        } else {
            self.focus = Some(index)
        }
    }
    fn click(&mut self, point: Position) {
        let (nav, body, _) = panes(self.size);
        let inner = Block::bordered().inner(nav);
        if let Some(i) = DocumentOutline::new(&self.doc)
            .follow(self.row())
            .hit_test(inner, point)
        {
            self.cursor.jump(&self.doc, self.doc.headings()[i].row);
            self.focus = None;
        } else if let Some(task) = self.doc.task_at(point, body, self.row()) {
            if self.session.toggle_task(task) {
                self.doc = self.session.prepare(body.width);
            }
        } else if let Some(i) = self.doc.link_at(point, body, self.row()) {
            self.activate(i);
        }
    }
}

impl App for Reader {
    type Message = Event;
    fn on_event(&self, event: Event) -> Option<Event> {
        match &event {
            Event::Key(key) if key.kind == KeyEventKind::Release => None,
            Event::Key(_) | Event::Mouse(_) | Event::Resize(_) => Some(event),
            _ => None,
        }
    }
    fn update(&mut self, msg: Event) -> Cmd<Event> {
        use KeyCode::*;
        match msg {
            Event::Resize(size) => {
                self.size = size;
                let width = panes(size).1.width;
                if width != self.doc.width() {
                    self.doc = self.session.prepare(width);
                    self.focus = None;
                }
            }
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => self.click(mouse.position),
                MouseEventKind::ScrollUp => self.scroll(-3),
                MouseEventKind::ScrollDown => self.scroll(3),
                _ => {}
            },
            Event::Key(k) => {
                let page = isize::try_from(self.size.height.saturating_sub(2).max(1))
                    .unwrap_or(isize::MAX);
                match k.code {
                    Char('q') | Esc => return Cmd::quit(),
                    Tab => self.focus_next(true),
                    BackTab => self.focus_next(false),
                    Enter => {
                        if let Some(i) = self.focus {
                            self.activate(i);
                        }
                    }
                    Char('[') => self.step(false),
                    Char(']') => self.step(true),
                    Up => self.scroll(-1),
                    Down => self.scroll(1),
                    PageUp => self.scroll(-page),
                    PageDown => self.scroll(page),
                    Home => self.scroll(isize::MIN),
                    End => self.scroll(isize::MAX),
                    Left => {
                        self.cursor.back();
                        self.focus = None;
                    }
                    Right => {
                        self.cursor.forward();
                        self.focus = None;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Cmd::none()
    }
    fn view(&self, frame: &mut Frame<'_>) {
        let (nav, body, help) = panes(frame.area().size());
        if !nav.is_empty() {
            let panel = Block::bordered().title_str(" Contents ");
            let inner = panel.inner(nav);
            frame.render_widget(panel, nav);
            frame.render_widget(DocumentOutline::new(&self.doc).follow(self.row()), inner);
        }
        self.doc
            .view(self.row())
            .render_opaque(body, frame.buffer_mut(), &self.rows);
        let hint = if let Some(i) = self.focus {
            for run in self
                .doc
                .link_regions(body, self.row())
                .filter(|r| r.index == i)
            {
                frame
                    .buffer_mut()
                    .set_style(run.rect, Style::new().add_modifier(Modifier::REVERSED));
            }
            self.doc.links()[i].href.as_ref()
        } else {
            "↑↓ Scroll   [ ] Section   Tab Link   Enter Follow   ← → History   q Quit"
        };
        frame.render_widget(hint, help);
    }
}

fn open(
    mut args: impl Iterator<Item = OsString>,
) -> Result<(ReadingSession, Option<JsonFile>), Box<dyn Error>> {
    let Some(first) = args.next() else {
        return Ok((ReadingSession::new(GUIDE), None));
    };
    if first == "--session" {
        let file = JsonFile::new(args.next().ok_or("expected a JSON session path")?, 1);
        if args.next().is_some() {
            return Err("expected one session path".into());
        }
        let session = file.load()?.unwrap_or_else(|| ReadingSession::new(GUIDE));
        Ok((session, Some(file)))
    } else {
        if args.next().is_some() {
            return Err("expected one Markdown path".into());
        }
        Ok((ReadingSession::new(std::fs::read_to_string(first)?), None))
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let (session, file) = open(std::env::args_os().skip(1))?;
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    let reader = Reader::new(session, size);
    #[cfg(unix)]
    let mut app = if let Some((path, asynchronous)) = std::env::var_os("RSTUI_ASYNC_INPUT_TRACE")
        .map(|path| (path, true))
        .or_else(|| std::env::var_os("RSTUI_INPUT_TRACE").map(|path| (path, false)))
    {
        let out = std::fs::File::create_new(path)?;
        let mut trace = rstui_devtools::InputTrace::new(4096, || {
            let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
            now.tv_sec as u128 * 1_000_000_000 + now.tv_nsec as u128
        })
        .with_frame_times()
        .with_classified_events(4096)
        .with_allocations();
        let app = if asynchronous {
            #[cfg(feature = "async")]
            {
                tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()?
                    .block_on(async {
                        rstui::runtime::prepare_async_driver().await;
                        rstui::run_async_with_observer(reader, &mut trace).await
                    })?
            }
            #[cfg(not(feature = "async"))]
            return Err("rebuild with --features async for an async input trace".into());
        } else {
            rstui::run_with_observer(reader, &mut trace)?
        };
        trace.write_csv(std::io::BufWriter::new(out))?;
        app
    } else {
        rstui::run(reader)?
    };
    #[cfg(not(unix))]
    let mut app = rstui::run(reader)?;
    if let Some(file) = file {
        app.session.remember(&app.cursor);
        file.save(&app.session)?;
    }
    Ok(())
}

#[test]
fn keyboard_pointer_resize_and_history() {
    let mut app = Harness::new(
        Reader::new(ReadingSession::new(GUIDE), Size::new(400, 120)),
        400,
        120,
    );
    let key = |code| Event::from(KeyEvent::from_code(code));
    app.handle(key(KeyCode::Tab));
    app.handle(key(KeyCode::Enter));
    assert_eq!(app.app().row(), app.app().doc.anchor("history").unwrap());
    app.resize(40, 8);
    assert_eq!(app.app().row(), app.app().doc.anchor("history").unwrap());
    app.handle(key(KeyCode::Left));
    assert_eq!(app.app().row(), 0);
    app.handle(key(KeyCode::Right));
    app.resize(400, 120);
    assert_eq!(app.app().row(), app.app().doc.anchor("history").unwrap());
    app.handle(
        MouseEvent::new(
            MouseEventKind::Down(MouseButton::Left),
            Position::new(2, 2),
            KeyModifiers::NONE,
        )
        .into(),
    );
    assert_eq!(app.app().row(), app.app().doc.anchor("navigation").unwrap());
    app.resize(1, 1);
    app.handle(key(KeyCode::Home));
    app.handle(key(KeyCode::BackTab));
    app.resize(400, 120);
    assert!(app.snapshot().contains("Contents"));
}

#[test]
fn checkbox_and_footnote_survive_session_restart() {
    let dir = tempfile::tempdir().unwrap();
    let file = JsonFile::new(dir.path().join("guide.json"), 1);
    let mut app = Reader::new(ReadingSession::new(GUIDE), Size::new(400, 120));
    let task = app.doc.tasks()[0];
    let body = panes(app.size).1;
    app.click(Position::new(
        body.x + task.column as u16,
        body.y + task.row as u16,
    ));
    assert!(app.doc.tasks()[0].checked);
    let footnote = app
        .doc
        .links()
        .iter()
        .position(|link| link.href == "#fn:1")
        .unwrap();
    app.activate(footnote);
    app.session.remember(&app.cursor);
    file.save(&app.session).unwrap();
    let restored = Reader::new(file.load().unwrap().unwrap(), Size::new(42, 18));
    assert!(restored.doc.tasks()[0].checked);
    assert_eq!(Some(restored.row()), restored.doc.footnote("1"));
}
