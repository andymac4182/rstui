//! Borrowed rendering of short, changing Markdown strings. Recognize the
//! complete input before painting so the full renderer can take over without
//! losing the original background. Share wrapping, emphasis, heading and
//! code highlighting rules with the document path.

use super::{
    Buffer, EmphasisToken, Markdown, MarkdownTheme, Rect, Style, atx_heading_level,
    atx_heading_text, diagram_lang, emphasis_style, extensions, fence_close, fence_open,
    find_backtick_run, find_emph_tok, highlight_runs, is_thematic_break, list_marker, setext_level,
    wrap_segment,
};
use rstui_core::Cell;

pub(super) const LIMIT: usize = 2048;

fn lines(src: &str) -> impl Iterator<Item = &str> {
    src.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l))
}

pub(super) fn supported(md: &Markdown<'_>) -> bool {
    if md.source.len() > LIMIT || extensions::frontmatter(&md.source).is_some() {
        return false;
    }
    let mut fence = None;
    for line in lines(&md.source) {
        let body = line.trim_start();
        if let Some(open) = fence {
            if fence_close(body, open) {
                fence = None;
            }
        } else if let Some((open, info)) = fence_open(body) {
            let lang = info.split_whitespace().next().unwrap_or("");
            if md.diagrams && diagram_lang(lang).is_some() {
                return false;
            }
            fence = Some(open);
        } else if !body.is_empty()
            && (line.len() - body.len() >= 4
                || body.starts_with('>')
                || body.contains(['&', '<', '|'])
                || body.contains("](")
                || (body.starts_with('[') && body.contains("]:"))
                || list_marker(line).is_some())
        {
            return false;
        }
    }
    true
}

pub(super) fn layout(
    md: &Markdown<'_>,
    width: u16,
    paint: Option<(Rect, &mut Buffer)>,
) -> Option<usize> {
    if width == 0 {
        return Some(0);
    }
    if !supported(md) {
        return None;
    }
    let output = Output {
        width: usize::from(width),
        top: md.scroll,
        paint,
        rows: 0,
    };
    Some(if md.source.len() <= 256 {
        render::<256>(md, output)
    } else {
        render::<LIMIT>(md, output)
    })
}

struct Output<'a> {
    width: usize,
    top: usize,
    paint: Option<(Rect, &'a mut Buffer)>,
    rows: usize,
}

impl Output<'_> {
    fn next(&mut self) -> Option<(Rect, &mut Buffer)> {
        let row = self.rows;
        self.rows += 1;
        let (area, buf) = self.paint.as_mut()?;
        let i = row.checked_sub(self.top)?;
        if i >= usize::from(area.height) {
            return None;
        }
        Some((
            Rect::new(area.x, area.y.checked_add(i as u16)?, area.width, 1),
            buf,
        ))
    }

    fn wrapped(&mut self, cells: &[(char, Style)]) {
        wrap_segment(cells, self.width, |a, b| {
            if let Some((row, buf)) = self.next() {
                let skip = usize::from(buf.area().x.saturating_sub(row.x));
                let width = (b - a) as u16;
                for (cell, &(ch, style)) in buf
                    .row_slice_mut(row.y, row.x..row.x.saturating_add(width))
                    .iter_mut()
                    .zip(cells[a..b].iter().skip(skip))
                {
                    cell.symbol = ch;
                    cell.apply_style(style);
                }
            }
        });
    }

    fn code(&mut self, line: &str, theme: &MarkdownTheme, in_block: &mut bool, caption: bool) {
        let Some((area, buf)) = self.next() else {
            if self.paint.is_some() && !caption && self.rows <= self.top {
                highlight_runs(line, theme, in_block, |_, _| {});
            }
            return;
        };
        buf.set_style(area, theme.code);
        let mut pos = area.position();
        let mut put = |text: &str, style: Style| {
            if pos.x < area.right() {
                pos = buf.set_str_clipped(pos, area.right() - pos.x, text, style);
            }
        };
        if caption {
            put(line, theme.code.patch(theme.code_lang));
        } else {
            highlight_runs(line, theme, in_block, &mut put);
        }
        if pos.x < area.right() {
            Cell::paint_slice(
                buf.row_slice_mut(pos.y, pos.x..area.right()),
                ' ',
                if caption {
                    theme.code.patch(theme.code_lang)
                } else {
                    theme.code
                },
            );
        }
    }
}

// The normalized paragraph never exceeds the original byte count. Soft
// breaks replace one newline. Each inline token and output cell consumes
// at least one input character.
#[inline(never)]
fn render<const N: usize>(md: &Markdown<'_>, mut out: Output<'_>) -> usize {
    let mut chars = ['\0'; N];
    let mut atoms = [Atom::Lit(' '); N];
    let mut cells = [(' ', Style::new()); N];
    let mut lines = lines(&md.source).peekable();
    let mut first = true;
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if t.is_empty() {
            continue;
        }
        if !first {
            out.rows += 1;
        }
        first = false;
        if let Some((fence, info)) = fence_open(t) {
            let mut comment = false;
            if let Some(lang) = info.split_whitespace().next() {
                out.code(lang, &md.theme, &mut comment, true);
            }
            for text in lines.by_ref() {
                if fence_close(text.trim_start(), fence) {
                    break;
                }
                out.code(text, &md.theme, &mut comment, false);
            }
            continue;
        }
        if is_thematic_break(t) {
            if let Some((row, buf)) = out.next() {
                buf.paint_region(row, '─', md.theme.rule);
            }
            continue;
        }
        let mut level = atx_heading_level(t);
        let mut n = 0;
        if let Some(h) = level {
            append(&mut chars, &mut n, atx_heading_text(t, h));
        } else {
            append(&mut chars, &mut n, t);
            while let Some(line) = lines.peek() {
                let next = line.trim_start();
                if let Some(h) = setext_level(next) {
                    level = Some(h);
                    lines.next();
                    break;
                }
                if next.is_empty()
                    || is_thematic_break(next)
                    || fence_open(next).is_some()
                    || atx_heading_level(next).is_some()
                {
                    break;
                }
                chars[n] = ' ';
                n += 1;
                append(&mut chars, &mut n, next);
                lines.next();
            }
        }
        let used = lex(&chars[..n], &mut atoms);
        let mut len = 0;
        emit(
            &atoms[..used],
            Style::new(),
            &md.theme,
            &chars,
            0,
            &mut |c, style| {
                let style = if let Some(h) = level {
                    style.patch(md.theme.heading).fg(md.theme.heading_color(h))
                } else {
                    style
                };
                cells[len] = (c, style);
                len += 1;
            },
        );
        out.wrapped(&cells[..len]);
    }
    out.rows
}

fn append(chars: &mut [char], n: &mut usize, text: &str) {
    for c in text.chars() {
        chars[*n] = c;
        *n += 1;
    }
}

#[derive(Clone, Copy)]
enum Atom {
    Lit(char),
    Delim(char),
    Code(u16, u16),
}

impl EmphasisToken for Atom {
    fn literal(&self) -> Option<char> {
        if let Self::Lit(c) = self {
            Some(*c)
        } else {
            None
        }
    }
    fn delimiter(&self) -> Option<char> {
        if let Self::Delim(c) = self {
            Some(*c)
        } else {
            None
        }
    }
}

fn lex(chars: &[char], out: &mut [Atom]) -> usize {
    let (mut i, mut n) = (0, 0);
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && chars.get(i + 1).is_some_and(char::is_ascii_punctuation) {
            out[n] = Atom::Lit(chars[i + 1]);
            i += 2;
        } else if ch == '`' {
            let fence = chars[i..].iter().take_while(|&&c| c == '`').count();
            if let Some(close) = find_backtick_run(chars, i + fence, fence) {
                let (mut a, mut b) = (i + fence, close);
                if b - a >= 2
                    && chars[a] == ' '
                    && chars[b - 1] == ' '
                    && chars[a..b].iter().any(|&c| c != ' ')
                {
                    a += 1;
                    b -= 1;
                }
                out[n] = Atom::Code(a as u16, b as u16);
                i = close + fence;
            } else {
                out[n..n + fence].fill(Atom::Lit(ch));
                n += fence;
                i += fence;
                continue;
            }
        } else {
            out[n] = if matches!(ch, '*' | '_' | '~') {
                Atom::Delim(ch)
            } else {
                Atom::Lit(ch)
            };
            i += 1;
        }
        n += 1;
    }
    n
}

fn emit(
    mut atoms: &[Atom],
    style: Style,
    theme: &MarkdownTheme,
    source: &[char],
    depth: usize,
    put: &mut impl FnMut(char, Style),
) {
    loop {
        let pair = if depth < super::MAX_NESTING {
            find_emph_tok(atoms)
        } else {
            None
        };
        for atom in &atoms[..pair.map_or(atoms.len(), |t| t.0)] {
            match *atom {
                Atom::Lit(c) | Atom::Delim(c) => put(c, style),
                Atom::Code(a, b) => {
                    let styled = style.patch(theme.code);
                    for &c in &source[usize::from(a)..usize::from(b)] {
                        put(c, styled);
                    }
                }
            }
        }
        let Some((open, n, close, delimiter)) = pair else {
            break;
        };
        emit(
            &atoms[open + n..close],
            emphasis_style(theme, style, n, delimiter),
            theme,
            source,
            depth + 1,
            put,
        );
        atoms = &atoms[close + n..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{Color, Modifier, Widget};

    fn compare(src: &str, w: u16) {
        let theme = MarkdownTheme {
            code: Style::new().fg(Color::Yellow).bg(Color::Black),
            code_lang: Style::new()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::ITALIC),
            ..Default::default()
        };
        let md = Markdown::new(src)
            .theme(theme)
            .style(Style::new().bg(Color::Red));
        let expected = md.lines(w);
        assert_eq!(layout(&md, w, None), Some(expected.len()), "{src:?} {w}");
        assert_eq!(md.line_count(w), expected.len());
        for y in (0..expected.len().min(7)).chain([expected.len(), usize::MAX]) {
            let clip = Rect::new(6, 4, w + 1, 8);
            let area = Rect::new(4, 3, w, 10);
            let mut seed = Cell::new('~');
            seed.apply_style(Style::new().fg(Color::Green).add_modifier(Modifier::BOLD));
            let mut actual = Buffer::filled(clip, seed);
            let mut wanted = actual.clone();
            wanted.set_style(area, md.style);
            super::super::paint_rows(&expected, y, area, &mut wanted);
            md.clone().scroll_rows(y).render(area, &mut actual);
            if let Some((i, (a, b))) = actual
                .cells()
                .iter()
                .zip(wanted.cells())
                .enumerate()
                .find(|(_, (a, b))| a != b)
            {
                panic!("{src:?} width={w} scroll={y} at {i}: {a:?}, expected {b:?}");
            }
        }
    }

    #[test]
    fn wrapped_rows_at_the_coordinate_limit_do_not_wrap() {
        // A literal Rect can extend beyond the normal constructor's clamp.
        let area = Rect {
            x: u16::MAX - 2,
            y: u16::MAX - 2,
            width: 60,
            height: 12,
        };
        let mut buf = Buffer::empty(Rect::new(area.x, area.y, 2, 2));
        Markdown::new("hello\n\nnext\n\nlast").render(area, &mut buf);
        assert_eq!(
            buf.cells()
                .iter()
                .map(|cell| cell.symbol)
                .collect::<String>(),
            "he  "
        );
    }

    #[test]
    fn short_bodies_match_owned_lines_at_seams_and_while_scrolling() {
        for src in [
            "",
            " \r\n",
            "     ",
            "  space  ",
            "α one *two* **three** 中文!",
            "It is **4**.\n\n`🔧 sum [ready]`",
            "### `This` **is** a title ###\n\n**_header_** \\\\and\\*escaped\n🌏.",
            "Title\n===\r\n\r\nTwo  α\nwords, \\*stars\\*, **_and_** ~~struck~~ text.\n\n___",
            "Tight\nsetext\n---\n\nPara *one **two** three* with `` a`b ``",
            "a\n```json\n{\n  \"id\": 42,\n  \"v\": [1, 2, 3]\n}\n```\n\nand after",
            "~~~rust\n/* comment\nstill */ let prefix = \"esc\\\"é\"; // trailing\n# note\n~~~",
            "Line\n\n```\n```\nend",
            "empty\n~~~\n",
            "```\nunterminated",
            "***\n   # left\n\n__bold__ _italics_ *space ~~crossed~~*",
        ] {
            for w in [1, 4, 6, 11, 23, 80] {
                compare(src, w);
            }
        }
        compare(&"abc ".repeat(512), 64);
    }

    #[test]
    fn delegating_never_leaves_a_partial_draw() {
        for src in [
            "plain\n\n> quote",
            "first\n\n    code",
            "before\n[link](url)",
            "---\na: b\n---\ntext",
            "* list",
            "before\n```mermaid\ngraph TD\nA-->B\n```",
            &"x".repeat(LIMIT + 1),
        ] {
            let md = Markdown::new(src).diagrams(true);
            let area = Rect::new(0, 0, 50, 7);
            let mut buf = Buffer::empty(area);
            assert_eq!(layout(&md, 50, Some((area, &mut buf))), None);
            assert!(buf.cells().iter().all(|c| *c == Cell::EMPTY));
        }
    }
}
