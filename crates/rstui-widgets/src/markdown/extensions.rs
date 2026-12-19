//! Document-oriented syntax. Keep extraction separate from display and
//! run it once per revision, outside the reader's navigation loop.

use super::Markdown;

/// A complete metadata section at the beginning of a document. The raw
/// body is available for an application-supplied YAML or TOML decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frontmatter<'a> {
    /// Content between the delimiter lines, with the original line endings.
    pub body: &'a str,
    /// The opening marker, either `---` or `+++`.
    pub marker: &'a str,
    pub(super) lines: usize,
}

impl<'a> Frontmatter<'a> {
    /// Simple top-level scalar entries in source order. Nested data, escapes,
    /// sequences and comments inside values require a format-aware parser.
    pub fn entries(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let separator = if self.marker == "---" { ':' } else { '=' };
        self.body.lines().filter_map(move |line| {
            if line.starts_with(char::is_whitespace) || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once(separator)?;
            let value = value.trim();
            if value.is_empty() || key.trim().is_empty() {
                return None;
            }
            let unquoted = ['"', '\'']
                .into_iter()
                .find_map(|q| value.strip_prefix(q)?.strip_suffix(q));
            Some((key.trim(), unquoted.unwrap_or(value)))
        })
    }
    /// Look up the first simple top-level scalar, preserving the value's case.
    #[must_use]
    pub fn get(self, key: &str) -> Option<&'a str> {
        self.entries().find_map(|(k, v)| (key == k).then_some(v))
    }
}

impl Markdown<'_> {
    /// Read leading metadata without laying out the document.
    #[must_use]
    pub fn frontmatter(&self) -> Option<Frontmatter<'_>> {
        frontmatter(&self.source)
    }
}

pub(super) fn frontmatter(text: &str) -> Option<Frontmatter<'_>> {
    let mut lines = text.split_inclusive('\n');
    let start = lines.next()?;
    let marker = start.trim_end();
    let delimiter = match marker {
        "---" => ':',
        "+++" => '=',
        _ => return None,
    };
    let mut end = start.len();
    let mut content = false;
    for (i, line) in lines.enumerate() {
        if line.trim_end() == marker || (marker == "---" && line.trim_end() == "...") {
            return content.then_some(Frontmatter {
                body: &text[start.len()..end],
                marker,
                lines: i + 2,
            });
        }
        if !content && !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            let (key, _) = line.split_once(delimiter)?;
            if key.trim().is_empty() {
                return None;
            }
            content = true;
        }
        end += line.len();
    }
    None
}

/// A highlighted blockquote category from a GitHub-style callout marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callout {
    /// Informational note.
    Note,
    /// Suggested technique.
    Tip,
    /// Important context.
    Important,
    /// Potential problem.
    Warning,
    /// Serious risk.
    Caution,
}
impl Callout {
    pub(super) fn parse(marker: &str) -> Option<Self> {
        [
            Self::Note,
            Self::Tip,
            Self::Important,
            Self::Warning,
            Self::Caution,
        ]
        .into_iter()
        .find(|item| {
            marker
                .trim()
                .strip_prefix("[!")
                .and_then(|s| s.strip_suffix(']'))
                .is_some_and(|s| s.eq_ignore_ascii_case(item.title()))
        })
    }
    /// Display heading.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }
    pub(super) fn color(self) -> rstui_core::Color {
        use rstui_core::Color::*;
        match self {
            Self::Note => Cyan,
            Self::Tip => Green,
            Self::Important => Magenta,
            Self::Warning => Yellow,
            Self::Caution => Red,
        }
    }
}

pub(super) fn footnote(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let (key, body) = trimmed.strip_prefix("[^")?.split_once("]:")?;
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    Some((key, body.trim()))
}

/// A task marker in a prepared list. Always regenerate the index after
/// changing the source. Coordinates refer to the unscrolled document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentTask {
    /// Row of the first line of the list item.
    pub row: usize,
    /// Column of the checkbox.
    pub column: usize,
    /// Whether the source has `[x]` or `[X]`.
    pub checked: bool,
    /// Byte offset of the middle character in the original source for
    /// top-level list items. Nested lists are display-only.
    pub byte: Option<usize>,
}
impl DocumentTask {
    /// Toggle a top-level task in the matching source revision. Return
    /// false if the original marker is no longer present at this offset.
    pub fn toggle(self, source: &mut String) -> bool {
        let Some(at) = self.byte else { return false };
        let Some(marker) = source.get(at.saturating_sub(1)..at.saturating_add(2)) else {
            return false;
        };
        if !matches!(
            (marker, self.checked),
            ("[ ]", false) | ("[x]" | "[X]", true)
        ) {
            return false;
        }
        source.replace_range(at..at + 1, if self.checked { " " } else { "x" });
        true
    }
}

pub(super) fn task(head: &str) -> Option<(bool, &str)> {
    let checked = match head.get(..3)? {
        "[ ]" => false,
        "[x]" | "[X]" => true,
        _ => return None,
    };
    let rest = &head[3..];
    (rest.is_empty() || rest.starts_with(char::is_whitespace))
        .then_some((checked, rest.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentCursor, DocumentKind};
    use rstui_core::{Buffer, Modifier, Position, Rect, Widget};

    #[test]
    fn only_complete_frontmatter_is_hidden_and_source_offsets_stay_original() {
        let text = "---\r\ntitle: \"Ångström\"\r\n# [a]: ignored\r\n---\r\n# Start\r\n\r\n[a]";
        let m = Markdown::new(text);
        assert_eq!(m.frontmatter().unwrap().get("title"), Some("Ångström"));
        let doc = m.prepare(36);
        assert_eq!(doc.headings()[0].row, 0);
        assert_eq!(&text[doc.blocks()[0].source.clone()], "# Start");
        assert!(doc.links().is_empty());
        assert_eq!(
            Markdown::new("+++\nmode='dev'\n+++")
                .frontmatter()
                .unwrap()
                .get("mode"),
            Some("dev")
        );
        for s in [
            "---\ntitle: no end\n# More",
            "---\nplain\n---",
            "intro\n---\na: b\n---",
        ] {
            assert!(Markdown::new(s).frontmatter().is_none());
        }
    }
    #[test]
    fn tasks_round_trip_source_with_multibyte_text_and_nested_lists() {
        let mut text = String::from(
            "# été\r\n\r\n- [ ] Check α\r\n  - [x] Nested\r\n- [X] Close\r\n- [x](link)",
        );
        let area = Rect::new(3, 2, 28, 8);
        let doc = Markdown::new(text.as_str()).prepare(area.width);
        assert_eq!(doc.tasks().len(), 3);
        assert_eq!(doc.links().len(), 1);
        assert!(doc.tasks()[1].byte.is_none());
        assert!(doc.tasks()[2].checked);
        let scroll = doc.tasks()[0].row;
        let mut buf = Buffer::empty(area);
        doc.view(scroll).render(area, &mut buf);
        for &task in doc.tasks() {
            let point = Position::new(
                area.x + task.column as u16,
                area.y + (task.row - scroll) as u16,
            );
            assert_eq!(doc.task_at(point, area, scroll), Some(task));
            assert_eq!(
                buf.get(point).unwrap().symbol,
                if task.checked { '☑' } else { '☐' }
            );
        }
        assert!(doc.tasks()[0].toggle(&mut text));
        assert!(!doc.tasks()[0].toggle(&mut text));
        assert!(!doc.tasks()[1].toggle(&mut text));
        assert!(doc.tasks()[2].toggle(&mut text));
        assert!(text.contains("- [x] Check α"));
        assert!(text.contains("- [ ] Close"));
        assert!(doc.task_at(Position::new(1, 1), area, scroll).is_none());
    }

    #[test]
    fn footnotes_register_late_and_return_after_reflow() {
        let start = "Please read [^Ref] and `[^Ref]`.";
        assert!(Markdown::new(start).prepare(28).links().is_empty());
        let text = format!(
            "{start}\n\n> [!WARNING]\n> Try [help](#help).\n\n## Help\n\n[^ref]: Read [more](#help).\n    line two"
        );
        let doc = Markdown::new(&text).prepare(24);
        assert_eq!(doc.links().len(), 3);
        assert_eq!(doc.links()[0].href, "#fn:ref");
        assert_eq!(
            doc.blocks()[1].kind,
            DocumentKind::Callout(Callout::Warning)
        );
        assert_eq!(doc.link_row(1), Some(doc.blocks()[1].rows.start + 1));
        assert_eq!(doc.blocks()[3].kind, DocumentKind::Footnote);
        let mut cursor = DocumentCursor::new(4);
        assert!(cursor.follow(&doc, doc.links()[0].href.as_ref()));
        assert_eq!(Some(cursor.row(&doc)), doc.footnote("ref"));
        let narrow = Markdown::new(&text).prepare(8);
        assert_eq!(Some(cursor.row(&narrow)), narrow.footnote("ref"));
        assert!(cursor.back());
        assert_eq!(cursor.row(&narrow), 0);
    }

    #[test]
    fn strike_is_bounded_and_respects_escapes_and_code() {
        let doc = Markdown::new("~~gone~~ ~a~ `~~literal~~` \\~\\~keep\\~\\~").prepare(44);
        let parts = &doc.lines()[0].spans;
        assert_eq!(parts[0].content, "gone");
        assert!(parts[0].style.add_modifier.contains(Modifier::CROSSED_OUT));
        assert!(
            parts[1..]
                .iter()
                .all(|s| !s.style.add_modifier.contains(Modifier::CROSSED_OUT))
        );
        let text = "~~word~~ ".repeat(12_000);
        assert!(Markdown::new(text).prepare(200).line_count() > 100);
    }

    #[test]
    fn shorter_fence_cannot_expose_links_or_markers_in_streamed_code() {
        let text = "````txt\n```\n> [!TIP]\n- [ ] Pending\n[^n]: text\n[link](target)";
        let doc = Markdown::new(text).prepare(30);
        assert_eq!(doc.blocks().len(), 1);
        assert!(doc.links().is_empty());
        assert!(doc.tasks().is_empty());
        let closed = format!("{text}\n````\n[link](live) [^n]");
        let doc = Markdown::new(closed).prepare(30);
        assert_eq!(doc.links().len(), 1);
        assert_eq!(doc.links()[0].href, "live");
    }
}
