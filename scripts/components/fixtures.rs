// Additional public widget projections that do not have their own demo.
fn supplement() {
    use rstui_ai::*;
    use rstui_core::{Buffer, KeyCode, KeyModifiers, Rect, Size, Widget};
    use rstui_kitchen_sink::{KitchenSink, Msg};
    use rstui_runtime::{App, Harness};

    let (w, h) = rstui_core::probe::grid(80, 16);
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    macro_rules! paint {
        ($widget:expr) => {{
            buf.reset();
            $widget.render(area, &mut buf);
            std::hint::black_box(&buf);
        }};
    }
    let halves = [rstui_core::Constraint::Fill(1); 2];
    paint!(
        rstui_widgets::Grid::from_slices(&halves, &halves)
            .spacing(1)
            .block(rstui_widgets::Block::bordered().title_str("tiles"))
    );
    paint!(Some("borrowed text"));
    paint!(
        rstui_widgets::StatusBar::new()
            .left("normal")
            .center("ok")
            .right("row 8")
    );
    paint!(String::from("owned text"));
    paint!(rstui_core::Span::raw("span"));
    paint!(rstui_core::Line::raw("line"));
    paint!(rstui_core::Text::from("one\ntwo"));
    let refs = [
        ("Manual".into(), "guide".into()),
        ("Index".into(), "index".into()),
    ];
    paint!(InlineCitation::new(2));
    paint!(InlineCitationCard::new(&refs));
    paint!(EnvVars::new(&refs));
    paint!(Checkpoint::new("Draft saved"));
    let steps = ["Open".to_string(), "Save".to_string()];
    paint!(Plan::new("Build", &steps).open(true));
    paint!(Suggestions::new(&steps));
    paint!(
        Task::new(
            "Build",
            &[TaskItem::text("Check tests"), TaskItem::file("lib.rs")]
        )
        .open(true)
    );
    paint!(ChainOfThought::new(&[
        ChainStep::new("Checking"),
        ChainStep::new("Formatting")
    ]));
    paint!(Artifact::new("Notes").description("Review"));
    let agent = AgentDef::new("Guide", "local", "Find references.")
        .tools(vec![AgentTool::new("index", "look up documentation")]);
    paint!(AgentCard::new(&agent));
    let info = CommitInfo::new("abcd123", "Refresh", "Lee", "today");
    paint!(
        Commit::new(
            &info,
            &[CommitFile::new("lib.rs", 12, 3, FileStatus::Modified)]
        )
        .open(true)
    );
    paint!(PackageInfo::new(&Package::new(
        "demo",
        "1.0",
        ChangeType::Added,
        "sample",
        vec![]
    )));
    paint!(TerminalView::new("running\nfinished\n"));
    paint!(WebConsole::new(&[
        ConsoleLog::new(ConsoleLevel::Log, "hello"),
        ConsoleLog::new(ConsoleLevel::Error, "test")
    ]));
    let suites = [TestSuite::new(
        "unit",
        vec![
            TestCase::new("one", TestStatus::Passed),
            TestCase::new("two", TestStatus::Failed),
        ],
    )];
    paint!(TestResults::new(Summary::new(1, 1, 0, 2), &suites).open(true));
    paint!(Reasoning::new("Status text").open(true));
    paint!(FileTree::new(&[
        FileNode::folder(0, "source", true),
        FileNode::file(1, "main.rs")
    ]));
    let schema = SchemaNode::leaf("record", "object")
        .children(vec![SchemaNode::leaf("id", "string").required(true)]);
    paint!(SchemaView::new(&schema));
    let trace = ParsedStackTrace::parse("Error: sample\n    at render (app.js:10:4)");
    paint!(StackTrace::new(&trace).open(true));
    paint!(
        ModelSelector::new(&[
            Model::new("one", "A", "Small"),
            Model::new("two", "B", "Large")
        ])
        .open(true)
    );
    paint!(MessageBranch::new(MessageBranchState::new(1, 3)));
    let msg = UiMessage::from_value(
        &serde_json::json!({"role":"user","parts":[{"type":"text","text":"Hello"}]}),
    );
    paint!(Message::new(&msg));

    let (w, h) = rstui_core::probe::grid(120, 40);
    let mut app = KitchenSink::new(Size::new(w, h));
    for key in ":a2ui".chars().map(KeyCode::Char).chain([KeyCode::Enter]) {
        let _ = app.update(Msg::Key(key, KeyModifiers::NONE));
    }
    let mut harness = Harness::new(app, w, h);
    harness.tick();
    std::hint::black_box(harness.backend());
}
