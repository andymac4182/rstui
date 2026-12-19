//! A tool approval, a generated form and a sign-in request.
use rstui_ai::{PendingActions, PendingQueue, PendingTask, ToolState, ToolUiPart};
use rstui_core::{RequestId, Terminal, TestBackend};
use rstui_widgets::{Block, FieldKind, FieldSpec, FormModel, Link};

fn main() {
    let mut terminal = Terminal::new(TestBackend::new(63, 8)).unwrap();
    let mut queue = PendingQueue::default();
    let owner = RequestId::next();
    let tool = ToolUiPart {
        tool_call_id: "inspect".into(),
        tool_name: "Read release notes".into(),
        input: None,
        output: None,
        error_text: None,
        state: ToolState::ApprovalRequested,
    };
    let _approval = queue.push(owner, PendingTask::Approval(tool)).unwrap();
    let form = FormModel::new([FieldSpec::new(1, "Title", FieldKind::Text).required()]).unwrap();
    let _question = queue
        .push(
            owner,
            PendingTask::Form {
                title: "Name the build".into(),
                model: Box::new(form),
            },
        )
        .unwrap();
    let _login = queue
        .push(
            owner,
            PendingTask::SignIn(Link::new("Review service", "https://example.org/")),
        )
        .unwrap();
    terminal
        .draw(|frame| {
            let block = Block::bordered().title_str(" Needs review ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            frame.render_widget(PendingActions::new(&queue), area);
        })
        .unwrap();
    print!("{}", terminal.backend());
}
