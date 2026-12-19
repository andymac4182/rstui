//! Interactive, local review queue. No network, account or file access.
//! Arrow keys navigate, Enter loads earlier turns, Tab switches between the
//! agents and review queue. Forms take text after Enter. Esc leaves editing.
use rstui_ai::*;
use rstui_core::{
    Backend, Color, Constraint, Event, Frame, KeyCode, Layout, MouseButton, MouseEventKind, Rect,
    ScrollState, Size, Style,
};
use rstui_crossterm::{CrosstermBackend, LifecycleOptions};
use rstui_runtime::{App, Cmd};
use rstui_widgets::{
    Block, FieldKind, FieldSpec, FormAction, FormModel, Link, Paragraph, RenderCache,
};
use std::{error::Error, num::NonZeroUsize};

struct Areas {
    bar: Rect,
    tree: Rect,
    queue: Rect,
    notes: Rect,
    media: Rect,
    help: Rect,
}

fn areas(size: Size) -> Areas {
    let [bar, main, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(Rect::from_size(size));
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(45), Constraint::Min(0)]).areas(main);
    let [tree, queue] =
        Layout::vertical([Constraint::Percentage(46), Constraint::Min(0)]).areas(left);
    let [notes, media] = Layout::vertical([Constraint::Min(0), Constraint::Length(6)]).areas(right);
    Areas {
        bar,
        tree,
        queue,
        notes,
        media,
        help,
    }
}

fn body(area: Rect) -> Rect {
    Block::bordered().inner(area)
}

fn message(id: &str, text: &str) -> UiMessage {
    UiMessage {
        id: id.to_owned(),
        role: Role::Assistant,
        parts: vec![UiPart::Text {
            text: text.to_owned(),
            state: StreamState::Done,
        }],
        metadata: None,
    }
}

struct Desk {
    size: Size,
    run: RunState,
    agents: AgentForest,
    queue: PendingQueue,
    histories: [(Transcript, ScrollState); 3],
    reviewing: bool,
    editing: bool,
    offset: usize,
    status: &'static str,
}

enum Msg {
    Input(Event),
    Page(HistoryRequest, UiMessage),
}

impl Desk {
    fn new(size: Size) -> Self {
        let mut run = RunState::default();
        let worker = run.start().unwrap();
        run.observe(worker, RunEvent::Waiting);
        let agents = AgentForest::new(vec![
            AgentNode::new(0, "Release lead", RunPhase::Waiting).earlier(true),
            AgentNode::new(1, "Reviewer", RunPhase::Streaming)
                .parent(0)
                .earlier(true),
            AgentNode::new(2, "Build", RunPhase::Complete)
                .parent(0)
                .earlier(true),
        ])
        .unwrap();
        let mut queue = PendingQueue::default();
        let _tool = queue
            .push(
                worker,
                PendingTask::Approval(ToolUiPart {
                    tool_call_id: "notes".into(),
                    tool_name: "Read release notes".into(),
                    state: ToolState::ApprovalRequested,
                    input: None,
                    output: None,
                    error_text: None,
                }),
            )
            .unwrap();
        let fields = FormModel::new([FieldSpec::new(7, "Version", FieldKind::Text)
            .required()
            .hint("Enter a version")])
        .unwrap();
        let _form = queue
            .push(
                worker,
                PendingTask::Form {
                    title: "Release version".into(),
                    model: Box::new(fields),
                },
            )
            .unwrap();
        let _login = queue
            .push(
                worker,
                PendingTask::SignIn(Link::new("Demo account", "https://example.org/")),
            )
            .unwrap();
        let width = body(areas(size).notes).width;
        let histories=[
            "**Release lead**\n\nReview the tool request, choose a version and confirm the demo account.",
            "**Reviewer**\n\nI am checking the release notes and examples.",
            "**Build**\n\nAll checks have passed.",
        ].map(|text|(Transcript::new(vec![message("now",text)],width),ScrollState::new()));
        Self {
            size,
            run,
            agents,
            queue,
            histories,
            reviewing: false,
            editing: false,
            offset: 0,
            status: "Local demo",
        }
    }
    fn tree(&mut self, action: AgentIntent) -> Cmd<Msg> {
        let page = self.agents.apply(action);
        self.offset = self
            .agents
            .reveal(self.offset, body(areas(self.size).tree).height);
        if let Some(request) = page {
            self.status = "Fetching earlier turns";
            return Cmd::perform(move || {
                Msg::Page(
                    request,
                    message("old", "**Earlier** · The release plan was saved."),
                )
            });
        }
        Cmd::none()
    }
    fn review(&mut self, action: PendingIntent) {
        match action {
            PendingIntent::Select { row, id } => {
                if self.queue.select(row, id) {
                    self.editing = false;
                }
            }
            PendingIntent::Decide(id, decision) => {
                if self.queue.decide(id, decision).is_some() {
                    self.status = match decision {
                        ConfirmationIntent::Approve => "Approved locally",
                        ConfirmationIntent::Deny => "Denied locally",
                    };
                }
            }
            PendingIntent::Focus(id, field) => {
                if let Some(form) = self.queue.form_mut(id) {
                    self.editing = form.focus(field);
                }
            }
            PendingIntent::Submit(id) => {
                if let Ok(Some(ticket)) = self.queue.submit(id) {
                    self.queue.finish_submit(id, &ticket, Ok(()));
                    self.status = "Version saved locally";
                    self.editing = false;
                } else {
                    self.status = "Check the form";
                    self.editing = true;
                }
            }
            PendingIntent::SignIn(id) => {
                if self.queue.sign_in(id).is_some() {
                    self.queue.signed_in(id);
                    self.status = "Simulated sign-in";
                }
            }
        }
        if self.queue.is_empty() {
            if let Some(id) = self.run.current() {
                self.run.observe(id, RunEvent::Finished);
                self.agents.set_phase(0, self.run.phase());
                self.agents.set_phase(1, RunPhase::Complete);
                self.status = "All requests resolved";
            }
        }
    }
    fn review_key(&mut self, key: KeyCode, area: Rect) {
        let Some(item) = self.queue.selected() else {
            return;
        };
        let id = item.id;
        if self.editing {
            if key == KeyCode::Esc {
                self.editing = false;
                return;
            }
            if let Some(form) = self.queue.form_mut(id) {
                if form.key(key) == FormAction::Submit {
                    self.review(PendingIntent::Submit(id));
                }
            }
        } else {
            let review = PendingActions::new(&self.queue);
            if let Some(intent) = review
                .key(key, area)
                .or_else(|| review.action_key(key, area))
            {
                self.review(intent);
            } else if key == KeyCode::Enter
                && matches!(&item.task, PendingTask::Form { .. })
                && !review.layout(area).2.is_empty()
            {
                self.editing = true;
            }
        }
    }
}

impl App for Desk {
    type Message = Msg;
    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Key(k) if k.is_press() => Some(Msg::Input(event)),
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                Some(Msg::Input(event))
            }
            Event::Resize(_) => Some(Msg::Input(event)),
            _ => None,
        }
    }
    fn update(&mut self, msg: Msg) -> Cmd<Msg> {
        let a = areas(self.size);
        let mut run_action = None;
        match msg {
            Msg::Page(request, page) => {
                if self.agents.finish(request, HistoryOutcome::Complete) {
                    let (history, scroll) = &mut self.histories[request.agent as usize];
                    history.prepend(vec![page], scroll, usize::from(body(a.notes).height));
                    scroll.scroll_to_top();
                    self.status = "Earlier history loaded";
                }
            }
            Msg::Input(Event::Resize(size)) => {
                self.size = size;
                let note = body(areas(size).notes);
                for (history, scroll) in &mut self.histories {
                    history.resize(note.width, scroll, usize::from(note.height));
                }
                self.offset = self
                    .agents
                    .reveal(self.offset, body(areas(size).tree).height);
            }
            Msg::Input(Event::Key(k)) => {
                if self.editing {
                    self.review_key(k.code, body(a.queue));
                } else {
                    match k.code {
                        KeyCode::Char('q') => return Cmd::quit(),
                        KeyCode::Char('r') => *self = Self::new(self.size),
                        KeyCode::Char('s') => run_action = Some(RunAction::Stop),
                        KeyCode::Tab => self.reviewing = !self.reviewing,
                        key if self.reviewing => self.review_key(key, body(a.queue)),
                        key => {
                            if let Some(action) =
                                AgentTree::new(&self.agents).key(key, body(a.tree))
                            {
                                return self.tree(action);
                            }
                        }
                    }
                }
            }
            Msg::Input(Event::Mouse(mouse)) => {
                let p = mouse.position;
                if let Some(action) = AgentTree::new(&self.agents)
                    .offset(self.offset)
                    .intent_at(p, body(a.tree))
                {
                    self.reviewing = false;
                    self.editing = false;
                    return self.tree(action);
                }
                if let Some(action) = PendingActions::new(&self.queue).intent_at(p, body(a.queue)) {
                    self.reviewing = true;
                    self.review(action);
                }
                run_action = RunStatus::new(&self.run).intent_at(p, a.bar);
            }
            _ => {}
        }
        match run_action {
            Some(RunAction::Stop) => {
                if let Some(worker) = self.run.apply(RunAction::Stop) {
                    self.queue.cancel_run(worker);
                    self.agents.cancel_history();
                    self.agents.set_phase(0, RunPhase::Stopped);
                    self.agents.set_phase(1, RunPhase::Stopped);
                    self.editing = false;
                    self.status = "Cancelled";
                }
            }
            Some(RunAction::Retry) => *self = Self::new(self.size),
            _ => {}
        }
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        let a = areas(frame.size());
        frame.render_widget(RunStatus::new(&self.run).detail(self.status), a.bar);
        let plain = Style::new();
        let accent = plain.fg(Color::Cyan);
        for (title, area, active) in [
            (" Agents ", a.tree, !self.reviewing),
            (" Needs review ", a.queue, self.reviewing),
            (" History ", a.notes, false),
            (" Recording ", a.media, false),
        ] {
            frame.render_widget(
                Block::bordered().title_str(title).border_style(if active {
                    accent
                } else {
                    plain
                }),
                area,
            );
        }
        frame.render_widget(
            AgentTree::new(&self.agents).offset(self.offset),
            body(a.tree),
        );
        frame.render_widget(PendingActions::new(&self.queue), body(a.queue));
        if let Some(id) = self.agents.selected() {
            let (history, scroll) = &self.histories[id as usize];
            frame.render_widget(history.view(scroll), body(a.notes));
        }
        frame.render_widget(
            MediaCard::new("review.ogg", "audio/ogg")
                .transcript("00:14 · Check the examples before the release."),
            body(a.media),
        );
        let help = if self.editing {
            "Type an answer   Enter send   Esc leave field"
        } else if self.reviewing {
            "↑↓ requests   y/n decision   Enter form or demo sign-in   Tab agents   s stop   r reset   q quit"
        } else {
            "↑↓ agents   ←→ expand   Enter earlier   Tab review   s stop   r reset   q quit"
        };
        frame.render_widget(Paragraph::plain(help).style(accent), a.help);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let size = CrosstermBackend::new(std::io::stdout()).size()?;
    RenderCache::new().scope(|| {
        rstui_crossterm::run_app_pooled(
            Desk::new(size),
            LifecycleOptions::default(),
            NonZeroUsize::MIN,
        )
    })?;
    Ok(())
}

#[test]
fn review_a_session_and_reload_history() {
    use rstui_core::KeyEvent;
    use rstui_runtime::Harness;
    let size = Size::new(400, 120);
    let mut app = Harness::new(Desk::new(size), size.width, size.height);
    let press = |code| Event::from(KeyEvent::from_code(code));
    app.handle(press(KeyCode::Down));
    app.handle(press(KeyCode::Enter));
    assert!(app.snapshot().contains("release plan"));
    app.handle(press(KeyCode::Tab));
    app.handle(press(KeyCode::Char('y')));
    app.handle(press(KeyCode::Enter));
    app.handle(press(KeyCode::Enter));
    assert_eq!(app.app().queue.len(), 2);
    app.handle(press(KeyCode::Char('3')));
    app.handle(press(KeyCode::Enter));
    assert_eq!(app.app().queue.len(), 1);
    app.handle(press(KeyCode::Enter));
    assert_eq!(app.app().run.phase(), RunPhase::Complete);
    app.handle(press(KeyCode::Char('r')));
    app.handle(press(KeyCode::Char('s')));
    assert!(app.app().queue.is_empty());
    assert_eq!(app.app().run.phase(), RunPhase::Stopped);
}
