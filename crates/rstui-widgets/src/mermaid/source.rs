//! Borrowed source iterators. Chart syntax strips trailing comments,
//! whereas board and packet labels can contain literal `%%`.
//! Keep these two preamble rules separate.

/// Significant chart lines, including the first keyword. Frontmatter
/// delimiters are only meaningful before the first content line.
pub(super) fn chart(src: &str) -> impl Iterator<Item = &str> {
    let mut front = false;
    let mut header = false;
    src.lines().filter_map(move |raw| {
        let line = raw.split_once("%%").map_or(raw, |(head, _)| head).trim();
        if !header && line == "---" {
            front = !front;
        } else if !front && !line.is_empty() {
            header = true;
            return Some(line);
        }
        None
    })
}

/// Keep indentation intact. Drop the first significant line only if it
/// begins with a recognized keyword. Bare bodies are common in tests
/// and editor previews.
pub(super) fn body<'a>(
    src: &'a str,
    keywords: &'static [&'static str],
) -> impl Iterator<Item = &'a str> {
    let mut front = false;
    let mut first = true;
    src.lines().filter(move |raw| {
        let line = raw.trim();
        if line == "---" {
            front = !front;
            return false;
        }
        if front || line.is_empty() || line.starts_with("%%") {
            return false;
        }
        if first {
            first = false;
            if let Some(word) = line.split_whitespace().next() {
                return !keywords.contains(&word);
            }
        }
        true
    })
}

/// Class, ER and state diagrams share a header, comments and a single
/// optional leading frontmatter block. Bare statements also work.
pub(super) fn declarations<'a>(
    src: &'a str,
    header: &str,
) -> impl Iterator<Item = &'a str> + use<'a> {
    let mut lines = src
        .lines()
        .map(super::strip_comment)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .peekable();
    if lines.next_if_eq(&"---").is_some() {
        lines.find(|s| *s == "---");
    }
    lines.next_if(|line| line.starts_with(header));
    lines
}

/// Visit the contents of a brace-delimited declaration. Each member
/// borrows its own row, even when the block ends on the first row.
pub(super) fn members<'a>(
    first: &'a str,
    lines: &mut impl Iterator<Item = &'a str>,
    mut member: impl FnMut(&'a str),
) {
    for line in std::iter::once(first).chain(lines) {
        if let Some((before, _)) = line.split_once('}') {
            member(before);
            return;
        }
        member(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_indentation_are_dialect_specific() {
        let src = "---\r\nx\r\n---\r\n%% pre\nkanban tabs\n  foo%%bar \n  ---\nx";
        assert!(chart(src).eq(["kanban tabs", "foo", "---", "x"]));
        assert!(body(src, &["kanban"]).eq(["  foo%%bar "]));
        assert!(body("  to do\n  kanban", &["kanban"]).eq(["  to do", "  kanban"]));
    }
}
