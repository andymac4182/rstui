use super::*;
use crate::{DiffTheme, Language};
use rstui_core::Color;

const PATCH: &str = "--- a/main.rs\n+++ b/main.rs\n@@ -3,4 +8,3 @@ f\n let a = 1;\n-let b = 2;\n-left\n+let c = 3;\n keep\n\\ No newline at end of file\n--- a/help\n+++ b/help\n@@ -90 +20,2 @@\n-old\n+new\n+tail\n";

#[test]
fn projection_matches_styles_and_windows_including_narrow_fallback() {
    for text in [
        PATCH,
        "",
        "@@@ -1,3 -1,2 +3,1 @@@\n--parent\n++merged\n  same\n",
        "old mode 100644\nnew mode 100755\nBinary files a/icon and b/icon differ\n",
        "@@ -10,3 +1,4 @@\r\n-x\tβ\r\n+abc\r\n\r\n+xyz\r\n-end\r\n+foo\r\n",
    ] {
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            for width in [0, 1, 9, 17, 18, 19, 21, 32, 58] {
                let build = || {
                    Diff::new(text)
                        .style(Style::new().fg(Color::Yellow))
                        .layout(layout)
                        .min_number_width(5)
                        .syntax(true)
                        .language(Language::Rust)
                        .col(1)
                        .theme(DiffTheme::default())
                };
                let doc = build().scroll(23).prepare(width);
                assert_eq!(doc.width(), width);
                assert_eq!(doc.row_count(), build().row_count(width));
                assert_eq!(doc.lines(), &build().lines(width));
                let area = Rect::new(7, 4, width, 3);
                let cache = RowCache::with_size(area.size());
                for y in (0..=doc.row_count()).chain([usize::MAX]) {
                    let mut expected = Buffer::empty(area);
                    let mut actual = Buffer::empty(area);
                    build().scroll(y).render(area, &mut expected);
                    doc.view(y).render(area, &mut actual);
                    let mut opaque = Buffer::filled(area, Cell::new('x'));
                    doc.view(y).render_opaque(area, &mut opaque, &cache);
                    assert_eq!(opaque, expected);
                    let view = doc
                        .view(y)
                        .highlight_row(y.saturating_add(1), Style::new().bg(Color::Blue));
                    view.render_opaque(area, &mut opaque, &cache);
                    let mut highlighted = Buffer::empty(area);
                    view.render(area, &mut highlighted);
                    assert_eq!(opaque, highlighted);
                    assert_eq!(
                        actual, expected,
                        "{layout:?} width {width} offset {y} {text:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn hit_tests_cover_replacements_context_headers_and_unpaired_lines() {
    for width in [37, 38] {
        let doc = Diff::new(PATCH).side_by_side().prepare(width);
        assert_eq!(doc.layout(), DiffLayout::Split);
        assert_eq!(doc.file_rows(), &[0, 7]);
        assert_eq!(doc.hunk_rows(), &[1, 8]);
        for row in 1..7 {
            assert_eq!(doc.hunk_at(row), Some(1));
        }
        assert_eq!(doc.hunk_at(7), None);
        assert_eq!(doc.hunk_at(9), Some(8));
        assert_eq!(doc.hunk_at(doc.row_count()), None);
        let area = Rect::new(7, 4, width + 1, 10);
        let view = doc.view(1);
        let d = area.x + (width - 1) / 2;
        let pos = |x, y| view.hit_test(area, Position::new(x, y));
        assert_eq!(view.window(area), 1..11);
        assert_eq!(pos(d, 4), doc.location(1));
        assert_eq!(pos(7, 5).unwrap().old_line, Some(3));
        assert_eq!(pos(d + 1, 5).unwrap().new_line, Some(8));
        assert_eq!(
            pos(7, 6),
            Some(DiffLocation {
                row: 3,
                side: DiffSide::Old,
                old_line: Some(4),
                new_line: None,
                kind: DiffRowKind::Replacement
            })
        );
        assert_eq!(
            pos(7 + width - 1, 6),
            Some(DiffLocation {
                row: 3,
                side: DiffSide::New,
                old_line: None,
                new_line: Some(9),
                kind: DiffRowKind::Replacement
            })
        );
        assert_eq!(pos(d, 6), None);
        assert_eq!(pos(d - 1, 7).unwrap().old_line, Some(5));
        assert_eq!(pos(d + 1, 7), None);
        assert_eq!(pos(d - 1, 13), None);
        assert_eq!(pos(d + 1, 13).unwrap().new_line, Some(21));
        assert_eq!(pos(7, 14), None);
        assert_eq!(pos(6, 6), None);
        assert_eq!(pos(7 + width, 6), None);
        assert_eq!(
            doc.view(usize::MAX).hit_test(area, Position::new(8, 5)),
            None
        );
        assert!(view.window(Rect::new(1, 1, 0, 4)).is_empty());
    }
}

#[test]
fn clipped_views_use_the_original_divider_and_apply_highlight_after_rendering() {
    let doc = Diff::new(PATCH.to_owned()).side_by_side().prepare(51);
    let area = Rect::new(4, 3, 20, 2);
    let view = doc.view(3).highlight_row(4, Style::new().bg(Color::Yellow));
    assert_eq!(
        view.hit_test(area, Position::new(23, 3)).unwrap().side,
        DiffSide::Old
    );
    let mut buf = Buffer::empty(Rect::new(0, 0, 80, 8));
    view.render(area, &mut buf);
    for x in 0..80 {
        assert_eq!(
            buf.get(Position::new(x, 4)).unwrap().bg == Color::Yellow,
            (4..24).contains(&x)
        );
    }
    let narrow = Diff::new(PATCH).side_by_side().prepare(8);
    let target = narrow.view(3).hit_test(area, Position::new(7, 3)).unwrap();
    assert_eq!(target.kind, DiffRowKind::Deletion);
    assert_eq!(target.side, DiffSide::Full);
    assert_eq!(narrow.layout(), DiffLayout::Unified);
}

#[test]
fn jumps_to_deep_rows_keep_full_line_numbers_after_the_source_is_dropped() {
    let n = 65_540usize;
    let doc = Diff::new(format!("@@ -1,{n} +7,{n} @@\n{}", " x\n".repeat(n))).prepare(24);
    let area = Rect::new(0, 0, 24, 5);
    assert_eq!(doc.row_count(), n + 1);
    assert_eq!(doc.view(n - 1).window(area), n - 1..n + 1);
    let target = doc
        .view(n - 1)
        .hit_test(area, Position::new(10, 1))
        .unwrap();
    assert_eq!(target.row, n);
    assert_eq!(target.old_line, Some(n as u32));
    assert_eq!(target.new_line, Some((n + 6) as u32));
    assert_eq!(doc.hunk_at(n), Some(0));
}
