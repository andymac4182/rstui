    // Probe action chips, attachments, non-ASCII model filters and
    // frame labels that exceed the inline formatting capacity.
    {
        use rstui_ai::{
            Artifact, ArtifactAction, Attachment, ChatStatus, Model, ModelSelector,
            ParsedStackTrace, PromptInput, StackTrace,
        };
        let actions = [
            ArtifactAction::new("Save"),
            ArtifactAction::new("Copy path"),
            ArtifactAction::new("λ".repeat(180)),
        ];
        paint!(Artifact::new("Build").actions(&actions));
        let chips = [
            Attachment::new("readme.txt"),
            Attachment::new("log"),
            Attachment::new("λ".repeat(180)),
        ];
        let model = rstui_core::TextArea::default();
        paint!(PromptInput::new(&model, ChatStatus::Ready).attachments(&chips));
        let models = [
            Model::new("one", "MÜNCHEN", "Δέλτα".repeat(32)),
            Model::new("two", "München", "Résumé"),
        ];
        paint!(ModelSelector::new(&models).filter("münchen / ").open(true));
        let trace = format!("Error: {}\n    at build ({}main.js:12:8)", "λ".repeat(300), "src/".repeat(80));
        let parsed = ParsedStackTrace::parse(&trace);
        paint!(StackTrace::new(&parsed).open(true));
    }
    {
        use rstui_ai::*;
        let long = "Évolution/".repeat(90);
        let package = Package::new(&long, "1.0", ChangeType::Added, "Package", vec![long.clone()]);
        paint!(PackageInfo::new(&package));
        let agent = AgentDef::new("Agent", &long, "Review").tools(vec![AgentTool::new("Read", &long)]);
        paint!(AgentCard::new(&agent));
        let commit = CommitInfo::new("ae000", &long, &long, "now");
        let files = [CommitFile::new(&long, 10, 3, FileStatus::Modified)];
        paint!(Commit::new(&commit, &files).open(true));
        let suites = [TestSuite::new("CI", vec![TestCase::new(&long, TestStatus::Passed)])];
        paint!(TestResults::new(Summary::new(1, 0, 0, 1), &suites).open(true));
        let tool = ToolUiPart {
            tool_name: long.clone(),
            tool_call_id: "call".into(),
            state: ToolState::ApprovalRequested,
            input: None,
            output: None,
            error_text: None,
        };
        paint!(Confirmation::new(&tool, None));
        let node = SchemaNode::leaf(&long,"string").required(true);
        paint!(SchemaView::new(&node).method("GET"));
        let block = || rstui_widgets::Block::bordered().title("Card");
        paint!(Snippet::new("cargo build").block(block()));
        paint!(WebConsole::new(&[]).block(block()));
    }
