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
