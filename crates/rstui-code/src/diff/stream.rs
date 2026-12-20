//! Paint a viewport from borrowed patch rows. No retained document is
//! needed. A sizing scan resolves the global gutters. The second scan
//! stops after the visible change group, including any offscreen partner.

use super::{
    BodyText, ChangeKind, Diff, DiffLayout, DiffRow, INTRA_LINE_MAX, Number, SPLIT_SEP, Side,
    body_styles, borrowed_rows, digits, fits_split, scan_rows, syntax, syntax_styles, words,
};
use rstui_core::{Buffer, Cell, Position, Rect, Style};
use syntax::SyntaxKind;

pub(super) fn render(diff: &Diff<'_>, area: Rect, buf: &mut Buffer) {
    let visible = area.intersection(buf.area());
    if visible.is_empty() {
        return;
    }
    let metrics = scan_rows(&diff.source, None);
    if diff.scroll >= metrics.total {
        return;
    }
    let num_w = digits(metrics.max_no).max(diff.min_number_width);
    let sign_w = metrics.sign_width.max(1);
    let split =
        diff.layout == DiffLayout::Split && fits_split(usize::from(area.width), num_w, sign_w);
    let mut view = View {
        diff,
        area,
        num_w,
        sign_w,
        split,
        buf,
    };
    let mut rows = borrowed_rows(&diff.source).peekable();
    let mut index = 0;
    let limit = diff.scroll.saturating_add(usize::from(area.height));
    while index < limit {
        let Some(&row) = rows.peek() else {
            break;
        };
        match row {
            DiffRow::Body {
                kind: ChangeKind::Deletion | ChangeKind::Addition,
                ..
            } => {
                let mut old = rows.clone();
                let mut deleted = 0;
                while rows
                    .next_if(|r| {
                        matches!(
                            r,
                            DiffRow::Body {
                                kind: ChangeKind::Deletion,
                                ..
                            }
                        )
                    })
                    .is_some()
                {
                    deleted += 1;
                }
                let mut new = rows.clone();
                let mut added = 0;
                while rows
                    .next_if(|r| {
                        matches!(
                            r,
                            DiffRow::Body {
                                kind: ChangeKind::Addition,
                                ..
                            }
                        )
                    })
                    .is_some()
                {
                    added += 1;
                }
                let pairs = deleted.max(added);
                let count = if split { pairs } else { deleted + added };
                if index + count > diff.scroll {
                    let mut old = old.by_ref().take(deleted);
                    let mut new = new.by_ref().take(added);
                    for k in 0..pairs.min(limit - index) {
                        let left = old.next();
                        let right = new.next();
                        let top = index + k;
                        let bottom = if split { top } else { top + deleted };
                        if (top >= diff.scroll && (left.is_some() || split))
                            || (right.is_some() && bottom >= diff.scroll && bottom < limit)
                        {
                            view.change(top, bottom, left, right);
                        }
                    }
                }
                index += count;
            }
            _ => {
                rows.next();
                if let Some(line) = view.line(index) {
                    if matches!(row, DiffRow::Body { .. }) {
                        if split {
                            view.split_line(line, Some(row), Some(row), None, None);
                        } else {
                            view.body(line, Some(row), None, None);
                        }
                    } else {
                        let style = row.header_style(&diff.theme);
                        view.buf.set_style(line, diff.style.patch(style));
                        let end = view.buf.set_fmt(
                            line.position(),
                            line.width,
                            format_args!("{row}"),
                            style,
                        );
                        if end.x < line.right() {
                            view.buf.paint_region(
                                Rect::new(end.x, line.y, line.right() - end.x, 1),
                                ' ',
                                style,
                            );
                        }
                    }
                }
                index += 1;
            }
        }
    }
}

struct View<'d, 'b> {
    diff: &'d Diff<'d>,
    area: Rect,
    num_w: usize,
    sign_w: usize,
    split: bool,
    buf: &'b mut Buffer,
}

impl View<'_, '_> {
    fn line(&self, index: usize) -> Option<Rect> {
        let i = index.checked_sub(self.diff.scroll)?;
        (i < usize::from(self.area.height))
            .then(|| Rect::new(self.area.x, self.area.y + i as u16, self.area.width, 1))
    }

    fn change(
        &mut self,
        top: usize,
        bottom: usize,
        old: Option<DiffRow<'_>>,
        new: Option<DiffRow<'_>>,
    ) {
        let mut left = [false; INTRA_LINE_MAX];
        let mut right = [false; INTRA_LINE_MAX];
        let (mut dm, mut am) = (None, None);
        if let (Some(DiffRow::Body { content: d, .. }), Some(DiffRow::Body { content: a, .. })) =
            (old, new)
        {
            if d.len() <= INTRA_LINE_MAX && a.len() <= INTRA_LINE_MAX {
                words::compare(d, a, &mut left, &mut right);
                dm = Some(&left[..]);
                am = Some(&right[..]);
            }
        }
        if self.split {
            if let Some(line) = self.line(top) {
                self.split_line(line, old, new, dm, am);
            }
        } else {
            if let (Some(line), Some(row)) = (self.line(top), old) {
                self.body(line, Some(row), None, dm);
            }
            if let (Some(line), Some(row)) = (self.line(bottom), new) {
                self.body(line, Some(row), None, am);
            }
        }
    }

    fn split_line(
        &mut self,
        line: Rect,
        left: Option<DiffRow<'_>>,
        right: Option<DiffRow<'_>>,
        dm: Option<&[bool]>,
        am: Option<&[bool]>,
    ) {
        let middle = line.x + (line.width - 1) / 2;
        self.buf.set_style(line, self.diff.style);
        self.body(
            Rect::new(line.x, line.y, middle - line.x, 1),
            left,
            Some(Side::Left),
            dm,
        );
        self.buf
            .set_cell(Position::new(middle, line.y), SPLIT_SEP, Style::new());
        self.body(
            Rect::new(middle + 1, line.y, line.right() - middle - 1, 1),
            right,
            Some(Side::Right),
            am,
        );
    }

    fn body(
        &mut self,
        area: Rect,
        row: Option<DiffRow<'_>>,
        side: Option<Side>,
        mask: Option<&[bool]>,
    ) {
        let Some(DiffRow::Body {
            kind,
            old_no,
            new_no,
            signs,
            content,
        }) = row
        else {
            self.buf.paint_region(area, ' ', Style::new());
            return;
        };
        let diff = self.diff;
        let (row_style, word_style) = body_styles(kind, &diff.theme);
        let gutter = diff.theme.gutter.patch(row_style);
        let (w, sw) = (self.num_w, self.sign_w);
        let start = if let Some(side) = side {
            let shown = Number(match side {
                Side::Left => old_no,
                Side::Right => new_no,
            });
            self.buf.set_fmt(
                area.position(),
                area.width,
                format_args!("{shown:>w$} {signs:<sw$} "),
                gutter,
            )
        } else {
            self.buf.set_style(area, diff.style.patch(row_style));
            let (old, new) = (Number(old_no), Number(new_no));
            self.buf.set_fmt(
                area.position(),
                area.width,
                format_args!("{old:>w$} {new:>w$} {signs:<sw$} "),
                gutter,
            )
        };
        let skip = self.buf.area().x.saturating_sub(start.x);
        let cells = self.buf.row_slice_mut(area.y, start.x..area.right());
        if cells.is_empty() {
            return;
        }
        let text = BodyText {
            content,
            mask,
            row_style,
            word_style,
            tab_width: diff.tab_width.max(1),
        };
        let mut i = 0;
        let n = cells.len();
        let col = diff.col.saturating_add(usize::from(skip));
        let put = |ch, style, len| {
            Cell::paint_slice(&mut cells[i..i + len], ch, style);
            i += len;
        };
        let remaining = if diff.syntax {
            let mut chars = ['\0'; INTRA_LINE_MAX];
            let mut kinds = [SyntaxKind::Plain; INTRA_LINE_MAX];
            let owned;
            let tokens = if let Some(tokens) =
                syntax::classify_into(content, diff.language, &mut chars, &mut kinds)
            {
                tokens
            } else {
                owned = syntax::line_tokens(content, diff.language, Default::default()).0;
                &owned
            };
            let styles = syntax_styles(&diff.theme);
            text.visit(col, n, |j| tokens[j].style(&styles), put)
        } else {
            text.visit(col, n, |_| Style::new(), put)
        };
        Cell::paint_slice(&mut cells[n - remaining..], ' ', row_style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::Language;
    use rstui_core::{Color, Modifier, Widget};

    #[test]
    fn streaming_matches_prepared_cells_at_window_and_pair_boundaries() {
        let patch = "diff --git a/old.rs b/new.rs\r\nindex 123..456\r\n--- a/old.rs\n+++ b/new.rs\n@@ -7,4 +1234,8 @@ fn α\n \
fn main() {\n-\tlet old=1;\n-deleted\n-last\n+\tlet new=2;\n+kept\n after\n+α長\n-😀\n+emoji\n+end\n\\ No newline at end of file\n\
--- a/old\n+++ /dev/null\n@@@ -1,2 -4,4 +10,2 @@@ label\n- left\n -right\n++replacement\n+\n  \n\
diff --git a/img b/img\nBinary files a/img and b/img differ\nGIT binary patch\n123\n";
        let base = Style::new()
            .fg(Color::Yellow)
            .add_modifier(Modifier::ITALIC)
            .remove_modifier(Modifier::BOLD);
        let cell = Cell {
            symbol: '!',
            fg: Color::Red,
            bg: Color::Blue,
            modifier: Modifier::BOLD,
        };
        for (layout, syntax) in [
            (DiffLayout::Split, false),
            (DiffLayout::Split, true),
            (DiffLayout::Unified, true),
        ] {
            for (w, col, tab) in [
                (1, 0, 4),
                (14, 3, 0),
                (41, 0, 4),
                (84, 6, 8),
                (99, usize::MAX, 3),
                (60, 1, usize::MAX),
            ] {
                let view = Diff::new(patch)
                    .style(base)
                    .layout(layout)
                    .syntax(syntax)
                    .language(Language::Rust)
                    .col(col)
                    .tab_width(tab);
                let expected = view.prepare(w);
                assert_eq!(expected.lines().len(), view.row_count(w));
                for y in (0..=expected.lines().len()).chain([usize::MAX]) {
                    for (x, h) in [(0, 1), (11, 4), (3, 17)] {
                        let viewport = Rect::new(5, 9, w, h);
                        let clip = Rect::new(x, 8, w + 3, h + 3);
                        let mut a = Buffer::filled(clip, cell);
                        let mut b = a.clone();
                        view.clone().scroll(y).render(viewport, &mut a);
                        expected.view(y).render(viewport, &mut b);
                        if let Some((i, (actual, want))) = a
                            .cells()
                            .iter()
                            .zip(b.cells())
                            .enumerate()
                            .find(|(_, (a, b))| a != b)
                        {
                            panic!(
                                "{layout:?} {syntax} {viewport:?} {clip:?} {y} {col} {tab} at {i}: {actual:?} != {want:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
