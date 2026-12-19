//! Hit tests must agree with the positions that were painted, including on clipped panels.
use rstui_ai::*;
use rstui_core::{Buffer, Position, Rect, Style, TextArea, Widget};
use rstui_widgets::{Badge, Block, Card};

#[test]
fn clipped_targets_match_the_rectangle_apis() {
    let actions = [
        ArtifactAction::new("Save"),
        ArtifactAction::new("λ"),
        ArtifactAction::new("..."),
    ];
    let artifact = Artifact::new("Summary").actions(&actions);
    let input = TextArea::default();
    let attachments = [Attachment::new("a"), Attachment::new("片.txt")];
    let prompt = PromptInput::new(&input, ChatStatus::Ready).attachments(&attachments);
    let models = [
        Model::new("1", "Ignore", "Model"),
        Model::new("2", "Acme", "CHAT"),
        Model::new("3", "Another", "chat"),
    ];
    let selector = ModelSelector::new(&models).filter("chat").open(true);
    let trace = ParsedStackTrace::parse(
        "Error: abort\n    at main (src/main.js:4:5)\n    at read (node:internal/fs:6:7)\n    at foo (src/foo.js:8:9)",
    );
    let stack = StackTrace::new(&trace).open(true).hide_internal(true);
    let choices = [
        "ignored".to_owned(),
        "A".to_owned(),
        "λδ".to_owned(),
        "last".to_owned(),
    ];
    let suggestions = Suggestions::new(&choices).gap(3).offset(1);
    let variables = [("mode".to_owned(), "release".to_owned())];
    let env = EnvVars::new(&variables);
    let tool = ToolUiPart {
        tool_call_id: "A".into(),
        tool_name: "Publish".into(),
        state: ToolState::ApprovalRequested,
        input: None,
        output: None,
        error_text: None,
    };
    let gate = Confirmation::new(&tool, None);
    for w in 0..42 {
        for h in 0..8 {
            let area = Rect::new(3, 2, w, h);
            let a = artifact.action_rects(area);
            let b = prompt.attachment_rects(area);
            let c = selector.row_rects(area);
            let d = stack.frame_rects(area);
            let original = stack.visible_frame_indices(area);
            let e = suggestions.pill_rects(area);
            let f = env.copy_rects(area);
            let mut buf = Buffer::empty(Rect::new(0, 0, 50, 12));
            PromptInput::new(&input, ChatStatus::Ready)
                .attachments(&attachments)
                .render(area, &mut buf);
            for target in &b {
                assert_eq!(buf.get(target.position()).unwrap().symbol, '✕');
            }
            for y in 1..=area.bottom() {
                for x in 2..=area.right() {
                    let p = Position::new(x, y);
                    let pick = |r: &[Rect]| r.iter().position(|r| r.contains(p));
                    assert_eq!(
                        artifact.intent_at(p, area),
                        pick(&a).map(ArtifactIntent::Action)
                    );
                    assert_eq!(
                        prompt.intent_at(p, area),
                        pick(&b)
                            .map(PromptInputIntent::RemoveAttachment)
                            .or_else(|| prompt
                                .action_rect(area)
                                .filter(|r| r.contains(p))
                                .map(|_| PromptInputIntent::Submit))
                    );
                    assert_eq!(
                        selector.intent_at(p, area),
                        pick(&c).map(|i| ModelSelectorIntent::Pick(i + 1))
                    );
                    assert_eq!(
                        stack.intent_at(p, area),
                        pick(&d).map(|i| StackTraceIntent::OpenFrame(original[i]))
                    );
                    assert_eq!(
                        suggestions.intent_at(p, area),
                        pick(&e).map(|i| SuggestionIntent::Pick(i + 1))
                    );
                    assert_eq!(
                        env.intent_at(p, area),
                        pick(&f).map(EnvVarsIntent::CopyRow).or_else(|| env
                            .toggle_rect(area)
                            .filter(|r| r.contains(p))
                            .map(|_| EnvVarsIntent::ToggleReveal))
                    );
                    assert_eq!(
                        gate.intent_at(p, area),
                        gate.approve_rect(area)
                            .filter(|r| r.contains(p))
                            .map(|_| ConfirmationIntent::Approve)
                            .or_else(|| gate
                                .deny_rect(area)
                                .filter(|r| r.contains(p))
                                .map(|_| ConfirmationIntent::Deny))
                    );
                }
            }
        }
    }
}

#[test]
fn long_labels_do_not_wrap_back_into_view() {
    let area = Rect::new(2, 3, 50, 6);
    let actions = [
        ArtifactAction::new("A".repeat(65536)),
        ArtifactAction::new("B"),
    ];
    let artifact = Artifact::new("Output").actions(&actions);
    let mut targets = artifact.action_targets(area);
    assert_eq!(targets.next(), None);
    assert_eq!(targets.next(), None);
    let input = TextArea::default();
    let chips = [Attachment::new("λ".repeat(65536)), Attachment::new("B")];
    assert_eq!(
        PromptInput::new(&input, ChatStatus::Ready)
            .attachments(&chips)
            .removal_targets(area)
            .count(),
        0
    );
}

#[test]
fn filter_spans_parts_and_lowercase_expansions() {
    let models = [
        Model::new("1", "MÜNCHEN", "Δέλτα"),
        Model::new("2", "İSTANBUL", "ΟΣ"),
        Model::new("3", "ababa", "abc"),
    ];
    for (term, i) in [
        ("chen / δ", 0),
        ("ΔΈ", 0),
        ("i\u{307}st", 1),
        ("ος", 1),
        ("οσ", 1),
        ("aba / a", 2),
    ] {
        assert_eq!(ModelSelector::new(&models).filter(term).matches(), [i]);
    }
    assert!(
        ModelSelector::new(&models)
            .filter("chenδ")
            .matches()
            .is_empty()
    );
}

#[test]
fn borrowed_fragments_preserve_clipping_and_styles() {
    let long = "α".repeat(900);
    let parts = ["title", "", " / ", long.as_str()];
    let text = parts.concat();
    let color = Style::new().fg(rstui_core::Color::Blue);
    for width in 0..29 {
        let full = Rect::new(0, 0, 40, 6);
        let area = Rect::new(2, 1, width, 4);
        let mut a = Buffer::empty(full);
        let mut b = a.clone();
        Badge::parts(&parts).style(color).render(area, &mut a);
        Badge::plain(&text).style(color).render(area, &mut b);
        assert_eq!(a, b);
        Card::new()
            .block(Block::bordered().title_parts(&parts))
            .header_parts(&parts)
            .footer_parts(&parts)
            .style(color)
            .render(area, &mut a);
        Card::new()
            .block(Block::bordered().title_str(&text))
            .header_str(&text)
            .footer_str(&text)
            .style(color)
            .render(area, &mut b);
        assert_eq!(a, b);
    }
}
