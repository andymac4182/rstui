//! Recognise complete blocks before either renderer consumes them. All
//! text slices refer to the original input. Joining paragraphs, resolving
//! links and computing styles happen only once the block is known.
use super::{
    Alignment, Callout, ListMarker, TaskMarker, atx_heading_level, atx_heading_text, extensions,
    fence_close, fence_open, is_thematic_break, list_marker, setext_level,
};
use crate::inline_vec::InlineVec;
use rstui_core::InlineText;
use std::fmt::Write;

pub(super) enum Part<'a> {
    Blank,
    Rule,
    Heading(u8, &'a str),
    Paragraph(Option<u8>, &'a [&'a str]),
    Code {
        lang: &'a str,
        lines: &'a [&'a str],
        indented: bool,
    },
    Footnote {
        label: &'a str,
        head: &'a str,
        more: &'a [&'a str],
    },
    Quote(&'a [&'a str]),
    Table(&'a [&'a str]),
    List(ListMarker),
}

/// One outer block. A list stops at its opening marker so that the
/// caller can collect its separate item boundaries with [list].
pub(super) fn take<'a>(lines: &'a [&'a str], i: &mut usize, depth: usize) -> Part<'a> {
    let start = *i;
    let line = lines[start];
    let trimmed = line.trim_start();
    *i += 1;
    if trimmed.is_empty() {
        return Part::Blank;
    }
    if let Some((fence, info)) = fence_open(trimmed) {
        let from = *i;
        while *i < lines.len() && !fence_close(lines[*i].trim_start(), fence) {
            *i += 1;
        }
        let body = &lines[from..*i];
        *i += usize::from(*i < lines.len());
        return Part::Code {
            lang: info.split_whitespace().next().unwrap_or(""),
            lines: body,
            indented: false,
        };
    }
    if line.len() - trimmed.len() >= 4 {
        let mut end = *i;
        while let Some(&l) = lines.get(*i) {
            if !l.trim().is_empty() {
                if l.len() - l.trim_start().len() < 4 {
                    break;
                }
                if !indented_line(l).is_empty() {
                    end = *i + 1;
                }
            }
            *i += 1;
        }
        if indented_line(line).is_empty() && end == start + 1 {
            end = start;
        }
        return Part::Code {
            lang: "",
            lines: &lines[start..end],
            indented: true,
        };
    }
    if let Some((label, head)) = extensions::footnote(line) {
        let from = *i;
        while lines.get(*i).is_some_and(|l| l.starts_with("    ")) {
            *i += 1;
        }
        return Part::Footnote {
            label,
            head,
            more: &lines[from..*i],
        };
    }
    if is_thematic_break(trimmed) {
        return Part::Rule;
    }
    if let Some(level) = atx_heading_level(trimmed) {
        return Part::Heading(level, atx_heading_text(trimmed, level));
    }
    if trimmed.starts_with('>') {
        if depth >= super::MAX_NESTING {
            return Part::Paragraph(None, &lines[start..*i]);
        }
        while lines.get(*i).is_some_and(|l| !l.trim().is_empty()) {
            *i += 1;
        }
        return Part::Quote(&lines[start..*i]);
    }
    if starts_table(lines, start) {
        *i += 1;
        while let Some(&l) = lines.get(*i) {
            if !l.contains('|') || alignments(l).is_some() {
                break;
            }
            *i += 1;
        }
        return Part::Table(&lines[start..*i]);
    }
    if let Some(marker) = list_marker(line) {
        if depth >= super::MAX_NESTING {
            return Part::Paragraph(None, &lines[start..*i]);
        }
        *i = start;
        return Part::List(marker);
    }
    while let Some(&l) = lines.get(*i) {
        let t = l.trim_start();
        if let Some(level) = setext_level(t) {
            let body = &lines[start..*i];
            *i += 1;
            return Part::Paragraph(Some(level), body);
        }
        if t.is_empty()
            || is_thematic_break(t)
            || extensions::footnote(l).is_some()
            || atx_heading_level(t).is_some()
            || fence_open(t).is_some()
            || t.starts_with('>')
            || list_marker(l).is_some()
            || starts_table(lines, *i)
        {
            break;
        }
        *i += 1;
    }
    Part::Paragraph(None, &lines[start..*i])
}

pub(super) fn indented_line(line: &str) -> &str {
    if line.trim().is_empty() {
        return "";
    }
    line.get(4..)
        .filter(|_| line.starts_with("    "))
        .unwrap_or_else(|| {
            let offset = line.char_indices().nth(4).map_or(line.len(), |(i, _)| i);
            &line[offset..]
        })
}

pub(super) fn join<const N: usize>(lines: &[&str], sep: char, trim: bool) -> InlineText<N> {
    let mut result = InlineText::default();
    for (i, &text) in lines.iter().enumerate() {
        if i > 0 {
            let _ = result.write_char(sep);
        }
        let _ = result.write_str(if trim { text.trim_start() } else { text });
    }
    result
}

pub(super) fn footnote(label: &str, head: &str, more: &[&str]) -> InlineText<512> {
    let mut text = InlineText::new(format_args!("**^{label}**  {head}"));
    for line in more {
        let _ = write!(text, " {}", line.trim_start());
    }
    text
}

pub(super) fn quote<'a>(lines: &[&'a str]) -> (Option<Callout>, InlineVec<&'a str, 24>) {
    let mut quoted = lines
        .iter()
        .map(|&line| {
            if let Some(t) = line.trim_start().strip_prefix('>') {
                t.strip_prefix(' ').unwrap_or(t)
            } else {
                line
            }
        })
        .peekable();
    let note = quoted.peek().and_then(|s| Callout::parse(s));
    if note.is_some() {
        quoted.next();
    }
    (note, quoted.collect())
}

#[derive(Default)]
pub(super) struct Item {
    start: usize,
    end: usize,
    indent: usize,
    pub(super) task: Option<TaskMarker>,
}

impl Item {
    pub(super) fn body<'a>(&self, lines: &[&'a str]) -> InlineVec<&'a str, 24> {
        let head = &lines[self.start][self.indent.min(lines[self.start].len())..];
        let mut body = InlineVec::default();
        body.push(extensions::task(head).map_or(head, |(_, text)| text));
        for &l in &lines[self.start + 1..self.end] {
            let trimmed = l.trim_start();
            let text = if !trimmed.is_empty() && l.len() - trimmed.len() >= self.indent {
                // A byte indentation can land inside a Unicode space.
                l.get(self.indent..).unwrap_or(trimmed)
            } else {
                trimmed
            };
            body.push(text);
        }
        while body.last().is_some_and(|s| s.is_empty()) {
            body.pop();
        }
        body
    }
}

/// Look ahead to the end of the list. A blank line before the last
/// item can change spacing inside every earlier item.
pub(super) fn list(lines: &[&str], i: &mut usize, first: ListMarker) -> (InlineVec<Item, 8>, bool) {
    let sibling =
        |m: ListMarker| m.indent == first.indent && m.ordered.is_some() == first.ordered.is_some();
    let mut items = InlineVec::default();
    let mut loose = false;
    while let Some(m) = lines
        .get(*i)
        .and_then(|l| list_marker(l))
        .filter(|m| sibling(*m))
    {
        let start = *i;
        let indent = m.indent + m.width;
        let head = &lines[start][indent.min(lines[start].len())..];
        let task = extensions::task(head).map(|(checked, _)| TaskMarker {
            checked,
            line: start,
            column: indent + 1,
            byte: None,
        });
        *i += 1;
        let mut blank = false;
        while let Some(&l) = lines.get(*i) {
            if l.trim().is_empty() {
                blank = true;
            } else if l.len() - l.trim_start().len() >= indent {
                loose |= blank;
            } else if let Some(next) = list_marker(l) {
                loose |= blank && sibling(next);
                break;
            } else if blank {
                break;
            }
            *i += 1;
        }
        items.push(Item {
            start,
            end: *i,
            indent,
            task,
        });
    }
    (items, loose)
}

fn starts_table(lines: &[&str], i: usize) -> bool {
    lines[i].contains('|') && lines.get(i + 1).and_then(|line| alignments(line)).is_some()
}

/// Split at unescaped pipes. Delay unescaping until a selected cell is
/// consumed so an over-wide row needs no extra strings for unused fields.
fn split(line: &str) -> impl Iterator<Item = &str> {
    let s = line.trim();
    let mut s = s.strip_prefix('|').unwrap_or(s);
    if s.ends_with('|') && !s.ends_with("\\|") {
        s = &s[..s.len() - 1];
    }
    let mut prev = ' ';
    s.split(move |c| {
        let separator = c == '|' && prev != '\\';
        prev = c;
        separator
    })
    .map(str::trim)
}

pub(super) fn alignments(line: &str) -> Option<InlineVec<Alignment, 16>> {
    if !line.contains('-') {
        return None;
    }
    let mut result = InlineVec::default();
    for cell in split(line) {
        let left = cell.starts_with(':');
        let right = cell.ends_with(':');
        if !cell.contains('-')
            || !cell[usize::from(left)..cell.len() - usize::from(right)]
                .bytes()
                .all(|c| c == b'-')
        {
            return None;
        }
        result.push(match (left, right) {
            (true, true) => Alignment::Center,
            (false, true) => Alignment::Right,
            _ => Alignment::Left,
        });
    }
    Some(result)
}

pub(super) fn cells(line: &str, count: usize, mut visit: impl FnMut(usize, &str)) {
    for (i, value) in split(line)
        .chain(std::iter::repeat(""))
        .take(count)
        .enumerate()
    {
        if !value.contains("\\|") {
            visit(i, value);
            continue;
        }
        let mut cell = InlineText::<128>::default();
        let mut rest = value;
        while let Some((before, after)) = rest.split_once("\\|") {
            let _ = cell.write_str(before);
            let _ = cell.write_char('|');
            rest = after;
        }
        let _ = cell.write_str(rest);
        visit(i, &cell);
    }
}
