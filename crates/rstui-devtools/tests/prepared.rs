//! Every document with a parsing cost has a prepared path. Count the first
//! complete draw on a fresh terminal, then scroll without a shared RenderCache.
#![cfg(feature = "ai")]

mod budget;

use budget::measure;
use rstui_ai::{
    Role, StreamState, ToolDocument, ToolState, ToolUiPart, Transcript, UiMessage, UiPart,
};
use rstui_code::Diff;
use rstui_core::{
    Color, Frame, Position, RowCache, ScrollState, Size, Style, Terminal, TestBackend,
};
use rstui_widgets::{JsonCanvas, Markdown, Mermaid, Structurizr};

const WIDTH: u16 = 400;
const HEIGHT: u16 = 120;
fn frames(name: &str, mut paint: impl FnMut(&mut Frame<'_>, usize)) {
    let mut term = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    measure(name, |i| {
        term.draw(|f| paint(f, i)).unwrap();
        assert!(
            term.backend()
                .buffer()
                .cells()
                .iter()
                .any(|c| c.symbol != ' '),
            "{name} at frame {i} was empty"
        );
    });
}

#[test]
fn fresh_draw_and_scroll() {
    // No prepared rows or RenderCache. Switch patches every frame and
    // include both row geometry and syntax in the measured interval.
    let make_patch = |v| {
        format!(
            "diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -1,500 +8,500 @@\n{}",
            format!(" let id = 123;\n-\tlet old = {v};\n+\tlet new = {v} + 1;\n").repeat(200)
        )
    };
    let patches = [make_patch(1), make_patch(9)];
    for split in [false, true] {
        frames(
            if split {
                "Diff direct split"
            } else {
                "Diff direct"
            },
            |f, i| {
                let view = Diff::new(patches[i % 2].as_str())
                    .syntax(true)
                    .language(rstui_code::Language::Rust)
                    .scroll(i % 250)
                    .col(i % 8);
                let view = if split { view.side_by_side() } else { view };
                f.render_widget(view, f.area())
            },
        );
    }
    let text = "### Results\n\n**Two** tasks completed\n\n- size\n- elapsed\n\n".repeat(300);
    let markdown = Markdown::new(text.as_str()).prepare(WIDTH);
    frames("Markdown", |f, i| {
        f.render_widget(markdown.view(i), f.area())
    });
    let rows = RowCache::with_size(Size::new(WIDTH, HEIGHT));
    frames("Markdown opaque", |f, i| {
        markdown
            .view(i)
            .render_opaque(f.area(), f.buffer_mut(), &rows)
    });
    let tool = ToolDocument::from_owned(
        ToolUiPart {
            tool_name: "bench".to_owned(),
            tool_call_id: "492".to_owned(),
            state: ToolState::OutputAvailable,
            input: None,
            output: Some(text.into()),
            error_text: None,
        },
        WIDTH,
    );
    frames("Tool", |f, i| {
        f.render_widget(tool.view().open(true).scroll_rows(i), f.area())
    });

    let messages = (0..2_000)
        .map(|i| UiMessage {
            id: i.to_string(),
            role: Role::Assistant,
            parts: vec![UiPart::Text {
                text: format!("**Task {i}**\n\nReady for review."),
                state: StreamState::Done,
            }],
            metadata: None,
        })
        .collect::<Vec<_>>();
    let history = Transcript::new(messages, WIDTH);
    let mut scroll = ScrollState::new();
    frames("Conversation", |f, i| {
        scroll.set_offset(i);
        f.render_widget(history.view(&scroll), f.area());
    });
    frames("Message", |f, i| {
        f.render_widget(history.message(1999 - i).unwrap(), f.area())
    });

    let patch = "@@ -1 +1 @@\n-let n = 100;\n+let n = 110;\n".repeat(5000);
    let doc = Diff::new(patch).side_by_side().prepare(WIDTH);
    let rows = RowCache::with_size(Size::new(WIDTH, HEIGHT));
    frames("Diff opaque", |f, i| {
        doc.view(i)
            .highlight_row(i + i % 120, Style::new().bg(Color::Blue))
            .render_opaque(f.area(), f.buffer_mut(), &rows)
    });
    frames("Diff", |f, i| {
        f.render_widget(
            doc.view(i)
                .highlight_row(i + i % 120, Style::new().bg(Color::Blue)),
            f.area(),
        )
    });

    let graph = "graph LR\nA[Queue] --> B[Build]\nclick B \"worker\"";
    let workspace = r#"workspace "Build" {
  model {
    operator = person "Operator"
    pipeline = softwareSystem "Pipeline"
    operator -> pipeline "Starts"
  }
  views {
    systemContext pipeline "Context" {
      include *
      autolayout tb
    }
  }
}"#;
    let source = r#"{"nodes":[
        {"id":"a","type":"text","text":"Queue","x":0,"y":0,"width":100,"height":100},
        {"id":"b","type":"link","url":"https://example.org/","x":150,"y":50,"width":120,"height":100}
    ],"edges":[{"id":"ab","fromNode":"a","toNode":"b","label":"Next"}]}"#;
    let size = Size::new(WIDTH + 50, HEIGHT + 12);
    let ai = rstui_ai::diagram::Diagram::new(graph);
    for (name, doc) in [
        ("Mermaid", Mermaid::new(graph).prepare(size)),
        ("Diagram", ai.prepare(size)),
        ("Structurizr", Structurizr::new(workspace).prepare(size)),
        ("JsonCanvas", JsonCanvas::new(source).prepare(size)),
    ] {
        frames(name, |f, i| {
            let offset = Position::new((i % 51) as u16, (i % 13) as u16);
            let view = doc
                .view()
                .offset(offset)
                .highlight_link(0, Style::new().fg(Color::Indexed(i as u8)));
            f.render_widget(view, f.area());
        });
    }
}
