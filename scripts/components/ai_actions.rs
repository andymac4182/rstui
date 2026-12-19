fn ai_actions_updates() {
    use rstui_ai::*;
    use rstui_core::{Position, Rect, TextArea};
    let area = Rect::new(10, 7, 400, 120);
    let model = TextArea::default();
    let chips = [Attachment::new("foo.txt"), Attachment::new("λ".repeat(180))];
    let actions = [
        ArtifactAction::new("Save"),
        ArtifactAction::new("н".repeat(220)),
    ];
    let artifact = Artifact::new("Output").actions(&actions);
    let input = PromptInput::new(&model, ChatStatus::Ready).attachments(&chips);
    let suggestions = ["文".repeat(120), String::from("Next")];
    let pills = Suggestions::new(&suggestions);
    let vars = [("mode".to_owned(), "release".to_owned())];
    let env = EnvVars::new(&vars);
    let models = [
        Model::new("ignored", "Other", "Example"),
        Model::new("one", "MÜNCHEN", "Δέλτα".repeat(400)),
    ];
    let selector = ModelSelector::new(&models).filter("münchen / δ").open(true);
    let parsed = ParsedStackTrace::parse("Error: task failed\n    at run (src/main.js:4:5)");
    let trace = StackTrace::new(&parsed).open(true);
    let cross = input.attachment_rects(area)[1].position();
    let action = artifact.action_rects(area)[1].position();
    let pick = selector.row_rects(area)[0].position();
    let check = || {
        assert_eq!(
            input.intent_at(cross, area),
            Some(PromptInputIntent::RemoveAttachment(1))
        );
        assert_eq!(
            artifact.intent_at(action, area),
            Some(ArtifactIntent::Action(1))
        );
        assert_eq!(
            selector.intent_at(pick, area),
            Some(ModelSelectorIntent::Pick(1))
        );
        assert_eq!(
            env.intent_at(Position::new(409, 8), area),
            Some(EnvVarsIntent::CopyRow(0))
        );
        assert_eq!(
            trace.intent_at(Position::new(19, 8), area),
            Some(StackTraceIntent::OpenFrame(0))
        );
        assert_eq!(
            pills.intent_at(Position::new(134, 7), area),
            Some(SuggestionIntent::Pick(1))
        );
    };
    check();
    let start = snapshot();
    for _ in 0..10_000 {
        check();
    }
    check_allocations(
        start,
        "60,000 clicks on attachments, artifacts, suggestions, models, environment and traces",
    );
}
