use super::*;
use crate::{LineLexer, line_overlay, line_tokens};
use rstui_core::Color;
use rstui_widgets::TextMark;

fn theme() -> SyntaxStyles {
    SyntaxStyles {
        keyword: Style::new().fg(Color::Blue),
        number: Style::new().fg(Color::Cyan),
        string: Style::new().fg(Color::Green),
        comment: Style::new().fg(Color::Red),
        function: Style::new().fg(Color::Yellow),
        type_: Style::new().fg(Color::Magenta),
        punctuation: Style::new().add_modifier(Modifier::DIM),
        ..Default::default()
    }
}

#[test]
fn semantic_palette_matches_line_lexer_across_languages_and_lines() {
    let src = "fn example() { /* hello\r\n\nλ */ let s = \"value\"; // ok\n# test\nreturn 42\n\"\"\"open\nend\"\"\"\n}";
    let mut scratch = LineLexer::with_capacity(12);
    for lang in [
        Language::Unknown,
        Language::Rust,
        Language::C,
        Language::Go,
        Language::Python,
        Language::JavaScript,
        Language::TypeScript,
        Language::Shell,
        Language::Json,
        Language::Markdown,
    ] {
        let doc = CodeDocument::new(src).lexical(lang);
        let styles = theme();
        let mut state = LexState::default();
        for (row, line) in src.lines().enumerate() {
            assert_eq!(doc.line(row), Some(line));
            let (expected, next) = line_overlay(line, lang, &styles, state);
            let (kinds, out) = scratch.tokens(line, lang, state);
            let (owned, final_state) = line_tokens(line, lang, state);
            assert_eq!(kinds, owned);
            assert_eq!(final_state, next);
            assert_eq!(out, next);
            assert_eq!(kinds, &doc.kinds[doc.range(row).unwrap()]);
            assert!(kinds.iter().map(|k| k.style(&styles)).eq(expected));
            state = next;
        }
    }
}

#[test]
#[cfg(feature = "rust")]
fn tree_sitter_highlighting_and_token_categories_stay_in_sync() {
    let src = "/* 漢 */ fn sum(a: u32) -> u32 {\r\n   a + 2\n}\n";
    let mut parser = Analyzer::new(TsLanguage::Rust);
    parser.set_source(src);
    let doc = CodeDocument::new(src).parsed(TsLanguage::Rust);
    assert_eq!(doc.language(), Language::Rust);
    assert_eq!(doc.char_count(), src.chars().count());
    assert_eq!(doc.kind(11), SyntaxKind::Function);
    for mut styles in [theme(), SyntaxStyles::default()] {
        styles.keyword = Style::new().bg(Color::Cyan);
        let actual = (0..doc.char_count()).map(|p| doc.kind(p).style(&styles));
        assert!(actual.eq(parser.highlight(&styles)));
    }
}

#[test]
fn overlays_have_character_offsets_and_preserve_neighboring_spans() {
    let mut doc = CodeDocument::new("🦀 λ{\"x\":1}!\r\nend\n");
    assert_eq!(doc.line_count(), 2);
    assert_eq!(doc.range(1), Some(13..16));
    assert_eq!(doc.lines(0..1), "🦀 λ{\"x\":1}!\r\n");
    assert_eq!(doc.lines(1..usize::MAX), "end\n");
    assert_eq!(doc.line(2), None);
    doc.apply([SemanticSpan::new(0..usize::MAX, SyntaxKind::Variable)]);
    doc.embedded(3..10, Language::Json);
    assert_eq!(doc.kind(2), SyntaxKind::Variable);
    assert_eq!(doc.kind(5), SyntaxKind::String);
    assert_eq!(doc.kind(8), SyntaxKind::Number);
    assert_eq!(doc.kind(10), SyntaxKind::Variable);
    doc.apply([
        SemanticSpan::new(8..9, SyntaxKind::Type),
        SemanticSpan::new(usize::MAX..usize::MAX, SyntaxKind::Plain),
    ]);
    assert_eq!(doc.kind(8), SyntaxKind::Type);
    assert_eq!(doc.kind(usize::MAX), SyntaxKind::Plain);
}

#[test]
fn focus_copy_marks_and_pointer_coordinates_share_one_viewport() {
    let doc = CodeDocument::from_file("foo.rs", "one\r\n  fn x\t🦀\r\n  // ok\nlast");
    let area = Rect::new(3, 7, 21, 3);
    let mark = Style::new()
        .fg(Color::Red)
        .add_modifier(Modifier::UNDERLINED);
    let marks = TextMarks::new(vec![TextMark::new(1, 3..4, mark)]);
    let styles = theme();
    let view = CodeBlock::new(&doc)
        .syntax(&styles)
        .file("foo.rs")
        .marks(&marks)
        .scroll(1, 2)
        .first_number(99)
        .focus(1..2);
    assert_eq!(view.copy_text(area, CopyCode::All), doc.source());
    assert_eq!(
        view.copy_text(area, CopyCode::Visible),
        "  fn x\t🦀\r\n  // ok\n"
    );
    assert_eq!(view.copy_text(area, CopyCode::Focus), "  fn x\t🦀\r\n");
    assert_eq!(view.inner(area), Rect::new(7, 8, 17, 2));
    let mut b = Buffer::empty(area);
    view.render(area, &mut b);
    let cell = |x, y| b.get(Position::new(x, y)).unwrap();
    assert_eq!(cell(7, 8).symbol, 'f');
    assert_eq!(cell(7, 8).fg, Color::Blue);
    assert_eq!(cell(8, 8).fg, Color::Red);
    assert!(
        cell(8, 8)
            .modifier
            .contains(Modifier::BOLD | Modifier::UNDERLINED)
    );
    assert!(cell(8, 9).modifier.contains(Modifier::DIM));
    assert_eq!(cell(11, 8).symbol, ' ');
    assert_eq!(cell(12, 8).symbol, '🦀');
    let hit = |x, y| view.hit_test(area, Position::new(x, y));
    assert_eq!(hit(18, 7), Some(CodeHit::Copy));
    assert_eq!(hit(4, 8), Some(CodeHit::Line(1)));
    assert_eq!(
        hit(8, 8),
        Some(CodeHit::Character {
            row: 1,
            column: 3,
            offset: 8
        })
    );
    assert_eq!(hit(17, 7), None);
    assert_eq!(hit(19, 8), None);
    assert_eq!(hit(2, 8), None);
    let clip = Rect::new(8, 7, 15, 3);
    let mut partial = Buffer::empty(clip);
    view.render(area, &mut partial);
    for p in clip.positions() {
        assert_eq!(b.get(p), partial.get(p));
    }
}

#[test]
fn large_offsets_empty_documents_and_collapsed_views_are_total() {
    let doc = CodeDocument::new(format!("{}OK\n\n", "x".repeat(120_000)));
    assert_eq!(doc.line(1), Some(""));
    let area = Rect::new(1, 1, 2, 1);
    let mut b = Buffer::empty(area);
    let view = CodeBlock::new(&doc)
        .numbers(false)
        .header(false)
        .scroll(0, 120_000);
    view.render(area, &mut b);
    assert_eq!(b.get(Position::new(1, 1)).unwrap().symbol, 'O');
    assert_eq!(
        view.hit_test(area, Position::new(2, 1)),
        Some(CodeHit::Character {
            row: 0,
            column: 120_001,
            offset: 120_001
        })
    );
    for doc in [&doc, &CodeDocument::new("")] {
        for w in 0..=8 {
            for h in 0..=3 {
                let area = Rect::new(1, 1, w, h);
                let mut b = Buffer::empty(area);
                for (y, x) in [(usize::MAX, 2), (0, usize::MAX), (0, 0)] {
                    let view = CodeBlock::new(doc).first_number(u64::MAX).scroll(y, x);
                    view.render(area, &mut b);
                    if y == usize::MAX || view.inner(area).is_empty() {
                        assert!(view.copy_text(area, CopyCode::Visible).is_empty());
                    }
                    for point in area.positions() {
                        if let Some(CodeHit::Character { .. }) = view.hit_test(area, point) {
                            panic!("overlapping the number gutter");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn both_palette_paths_match_each_individual_semantic_style() {
    use SyntaxKind::*;
    let kinds = [
        Plain,
        Keyword,
        String,
        Number,
        Comment,
        Function,
        Type,
        Constant,
        Variable,
        Operator,
        Punctuation,
        Attribute,
        Namespace,
    ];
    for text in ["ABCDE\tFGHIJKL", "ABCDΔ\tFG오IJKL"] {
        let mut doc = CodeDocument::new(text);
        doc.apply(
            kinds
                .iter()
                .enumerate()
                .map(|(i, &kind)| SemanticSpan::new(i..i + 1, kind)),
        );
        let initial = Style::new()
            .fg(Color::Yellow)
            .bg(Color::Black)
            .add_modifier(Modifier::ITALIC);
        let colors = SyntaxStyles {
            keyword: Style::new().fg(Color::Blue),
            variable: Style::new().fg(Color::Cyan),
            namespace: Style::new().fg(Color::Green),
            ..Default::default()
        };
        let rich = SyntaxStyles {
            namespace: Style::new()
                .remove_modifier(Modifier::ITALIC)
                .bg(Color::Magenta),
            attribute: Style::new().fg(Color::Red),
            ..theme()
        };
        for palette in [colors, rich] {
            let mut buf = Buffer::empty(Rect::new(10, 1, 13, 1));
            CodeBlock::new(&doc)
                .header(false)
                .numbers(false)
                .style(initial)
                .syntax(&palette)
                .render(buf.area(), &mut buf);
            for (i, ch) in text.chars().enumerate() {
                let mut cell = rstui_core::Cell::new(if ch.is_control() { ' ' } else { ch });
                cell.apply_style(initial)
                    .apply_style(kinds[i].style(&palette));
                assert_eq!(buf.cells()[i], cell);
            }
        }
    }
}
