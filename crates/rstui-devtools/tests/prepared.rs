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

fn direct_messages() {
    use rstui_ai::{Conversation, Message, Tool};

    let messages = (0..1024)
        .map(|i| {
            let tool = ToolUiPart {
                tool_name: "build".into(),
                tool_call_id: format!("job-{i}"),
                state: ToolState::OutputAvailable,
                input: Some(r#"{"check":true}"#.parse().unwrap()),
                output: Some(
                    format!(r#"{{"checked":{i},"warnings":[]}}"#)
                        .parse()
                        .unwrap(),
                ),
                error_text: None,
            };
            UiMessage {
                id: i.to_string(),
                role: Role::Assistant,
                metadata: None,
                parts: vec![
                    UiPart::Text {
                        text: format!("**Review** finished {i} tests."),
                        state: StreamState::Streaming,
                    },
                    UiPart::Tool(tool),
                ],
            }
        })
        .collect::<Vec<_>>();
    let mut scope = rstui_widgets::RenderCache::new();
    scope.scope(|| {
        let mut warm = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        warm.draw(|f| f.render_widget(Message::new(&messages[0]), f.area()))
            .unwrap();
        frames("Streaming updates", |f, i| {
            f.render_widget(Message::new(&messages[i + 1]), f.area())
        });
    });
    frames("Message direct", |f, i| {
        f.render_widget(Message::new(&messages[i]), f.area())
    });
    let scroll = ScrollState::new();
    frames("Chat direct", |f, i| {
        f.render_widget(Conversation::new(&messages[i..i + 20], &scroll), f.area())
    });
    frames("Tool direct", |f, i| {
        let tool = messages[i].tool_parts().next().unwrap();
        f.render_widget(Tool::new(tool).open(true).scroll_rows(i % 7), f.area());
    });
}

#[test]
fn fresh_draw_and_scroll() {
    direct_messages();
    // Exercise changing, linked Markdown with the diagram inside the
    // viewport. The pointer position is in screen coordinates after scroll.
    let content = r#"# Inbox
Open the [review][id] for **changes**.

- [x] received
- [ ] reply

> An *inline* preview.

| State | Owner |
| :--- | ---: |
| Ready | @me |

~~~mermaid
graph TD
A[Review] -->|check| B{OK?}
B --> C[Post]
~~~

[id]: https://example.com/review"#;
    let update = content.replace("Ready", "Queued").replace("Post", "Hold");
    let sources = [content, update.as_str()];
    let viewport = rstui_core::Rect::new(0, 0, WIDTH, HEIGHT);
    let points = [0, 1].map(|i| {
        Markdown::new(sources[i])
            .diagrams(true)
            .focused_link(0)
            .scroll_rows(i)
            .link_regions(viewport)[0]
            .rect
            .position()
    });
    frames("Markdown + hit", |f, i| {
        let index = i % 2;
        let md = Markdown::new(sources[index])
            .streaming(true)
            .diagrams(true)
            .focused_link(0)
            .scroll_rows(index);
        let area = f.area();
        assert_eq!(
            md.with_link_at(points[index], area, |n, url| (
                n,
                url == "https://example.com/review"
            )),
            Some((0, true))
        );
        f.render_widget(md, area);
    });
    // A changing flowchart needs both click geometry and the new raster.
    // Count both from source, even on the first draw of the new diagram.
    let chart = "graph TD\nsubgraph Work queue\nA[Agent] -->|run| B{Tool?}\nB --> C[Result]\nB --> D[Retry]\nend\nD --> A\nstyle C fill:#86efac\nclick C \"#reply\"";
    let changed = chart.replace("[Result]", "[Done]").replace("run", "call");
    let area = rstui_core::Rect::new(0, 0, 400, 120);
    let inputs = [chart, changed.as_str()].map(|source| {
        let target = Mermaid::new(source).link_regions(area)[0].rect.position();
        (source, target)
    });
    frames("Flow + hit", |f, i| {
        let (source, target) = inputs[i % 2];
        let graph = Mermaid::new(source);
        assert_eq!(graph.link_at(target, f.area()), Some(0));
        let area = f.area();
        f.render_widget(graph, area);
    });
    const DSL: &str = r#"workspace "Big Bank plc" "Internet banking." {
  model {
    customer = person "Personal Customer" "A customer of the bank."
    banking = softwareSystem "Internet Banking System" "Lets customers view accounts." {
      web = container "Web Application" "Delivers the static content and SPA." "Java/Spring"
      spa = container "Single-Page App" "The banking UI." "JavaScript/React"
      api = container "API Application" "Banking logic over a JSON API." "Java/Spring"
      db = container "Database" "Stores accounts, transactions." "Oracle"
    }
    mainframe = softwareSystem "Mainframe Banking" "The core banking system." "Existing System,External"
    email = softwareSystem "E-mail System" "Microsoft Exchange." "External"

    customer -> banking "Views accounts and makes payments using"
    customer -> web "Visits bigbank.com using" "HTTPS"
    web -> spa "Delivers"
    spa -> api "Makes API calls to" "JSON/HTTPS"
    api -> db "Reads from and writes to" "JDBC"
    api -> mainframe "Makes API calls to" "XML/HTTPS"
    api -> email "Sends e-mail using"
    email -> customer "Sends e-mails to"
  }
  views {
    systemContext banking "Context" "The system context for Internet Banking." {
      include *
      autolayout tb
    }
    container banking "Containers" "The containers of the Internet Banking System." {
      include *
      autolayout tb
    }
  }
}"#;
    let updated = DSL.replace("Web Application", "Client");
    frames("C4 direct", |f, i| {
        let src = if i % 2 == 0 { DSL } else { &updated };
        f.render_widget(Structurizr::new(src).view(i / 2 % 2), f.area());
    });
    // Count parsing and layout too. Change a node and an edge on every
    // draw so a cached raster cannot satisfy the next projection.
    const CANVAS: &str = r##"{"nodes":[
        {"id":"g","type":"group","label":"Tasks","x":0,"y":0,"width":120,"height":60},
        {"id":"a","type":"text","text":"Check\nhistory","color":"#86efac","x":4,"y":5,"width":30,"height":26},
        {"id":"b","type":"file","file":"src/main.rs","subpath":"#top","x":50,"y":23,"width":29,"height":17},
        {"id":"c","type":"link","url":"https://example.org/","x":90,"y":29,"width":28,"height":27}
    ],"edges":[{"id":"e","fromNode":"a","toNode":"b","label":"opens"}]}"##;
    let next = CANVAS
        .replace("history", "status")
        .replace("opens", "reads");
    frames("Canvas direct", |f, i| {
        let area = f.area();
        f.render_widget(
            JsonCanvas::new(if i % 2 == 0 { CANVAS } else { &next }),
            area,
        );
    });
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
