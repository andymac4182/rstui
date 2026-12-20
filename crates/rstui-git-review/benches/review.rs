//! Scroll a multi-file patch through the whole review app, including
//! input, scroll clamping, the history, status bar and terminal diff.
//! Run with `cargo bench -p rstui-git-review --bench review`.

use std::fmt::Write;
use std::time::Instant;

use rstui_core::{KeyCode, KeyEvent, Terminal, TestBackend};
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use rstui_git_review::{Commit, Config, GitReview, Loaded, LogRow, Msg};
use rstui_runtime::App;

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

fn loaded_review() -> GitReview {
    let mut app = GitReview::new(Config::default());
    let rows = (0..400)
        .map(|i| LogRow {
            art: "* ".into(),
            commit: Some(Commit {
                sha: format!("{i:040x}"),
                short: format!("{i:07x}"),
                subject: if i % 2 == 0 {
                    format!("Update revision {i}")
                } else {
                    format!("Fix revision {i}")
                },
                author: "Reviewer".into(),
                date: "2026-01-02".into(),
            }),
        })
        .collect();
    // Drop the git commands and supply their results directly. No
    // dependency on the checkout, network, git config or commit history.
    drop(app.update(Msg::Loaded(Ok(Loaded {
        rows,
        branch: "main".into(),
    }))));
    let mut patch = String::new();
    for file in 0..100 {
        writeln!(patch, "diff --git a/lib{file}.rs b/lib{file}.rs\n--- a/lib{file}.rs\n+++ b/lib{file}.rs\n@@ -1,70 +1,70 @@").unwrap();
        for line in 0..70 {
            writeln!(
                patch,
                "-const N{line}: usize = {line};\n+const N{line}: usize = {};",
                line + 1
            )
            .unwrap();
        }
    }
    drop(app.update(Msg::Diff {
        sha: format!("{:040x}", 0),
        res: Ok(patch),
    }));
    app
}

fn main() {
    let mut app = loaded_review();
    let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
    let mut press = |terminal: &mut Terminal<TestBackend>, key| {
        let event = KeyEvent::from_code(key).into();
        let message = app.on_event(event).unwrap();
        drop(app.update(message));
        terminal.draw(|frame| app.view(frame)).unwrap();
    };
    for (layout, glyph) in [("unified", '≡'), ("split", '◫')] {
        if layout == "split" {
            press(&mut terminal, KeyCode::Char('s'));
        }
        press(&mut terminal, KeyCode::PageUp);
        let first = terminal.backend().buffer().clone();
        let text = terminal.backend().to_string();
        assert!(text.contains("lib0.rs") && text.contains(glyph));
        press(&mut terminal, KeyCode::PageDown);
        assert_ne!(terminal.backend().buffer(), &first);
        press(&mut terminal, KeyCode::PageUp);
        assert_eq!(terminal.backend().buffer(), &first);
        let start = Instant::now();
        let before = HeapCounters::read();
        for i in 0..1000 {
            press(
                &mut terminal,
                if i % 40 < 20 {
                    KeyCode::PageDown
                } else {
                    KeyCode::PageUp
                },
            );
        }
        let delta = HeapCounters::read().delta(&before);
        let fps = 1000.0 / start.elapsed().as_secs_f64();
        assert_eq!(delta, HeapCounters::default(), "{layout}");
        assert_eq!(terminal.backend().buffer(), &first);
        println!(
            "Git review {layout} at 400×120, 1,000 frames, {fps:.0} FPS, 0 allocations and 0 bytes"
        );
    }
    let edit = [
        KeyCode::Char('/'),
        KeyCode::Char('U'),
        KeyCode::Char('p'),
        KeyCode::Backspace,
        KeyCode::Esc,
    ];
    for key in edit {
        press(&mut terminal, key);
        if key == KeyCode::Char('p') {
            let narrow = terminal.backend().to_string();
            assert!(narrow.contains("Commits 200") && narrow.contains("lib0.rs"));
        }
    }
    assert!(terminal.backend().to_string().contains("Commits 400"));
    let first = terminal.backend().buffer().clone();
    let before = HeapCounters::read();
    for _ in 0..25 {
        for key in edit {
            press(&mut terminal, key);
        }
    }
    let delta = HeapCounters::read().delta(&before);
    assert_eq!(delta, HeapCounters::default(), "edit an ASCII filter");
    assert_eq!(terminal.backend().buffer(), &first);
    assert!(terminal.backend().to_string().contains("lib0.rs"));
    println!("Git review filter, same selected commit, 125 frames, 0 allocations and 0 bytes");
}
