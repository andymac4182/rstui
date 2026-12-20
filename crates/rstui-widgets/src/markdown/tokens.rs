//! Borrow code, label and destination ranges. Both the navigation model
//! and a streaming draw use the same delimiter and bracket rules.
use super::refs::Destination;
use super::{EmphasisToken, find_backtick_run};
use std::fmt::Write;

#[derive(Clone, Copy)]
pub(super) enum Token<'a> {
    Lit(char),
    Delim(char),
    Code(&'a [char]),
    Link {
        label: &'a [char],
        dest: &'a [char],
        email: bool,
    },
    Image(&'a [char]),
}

impl Default for Token<'_> {
    fn default() -> Self {
        Self::Lit(' ')
    }
}

impl EmphasisToken for Token<'_> {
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

pub(super) fn href(dest: &[char], email: bool) -> Destination {
    let mut text = Destination::default();
    if email {
        let _ = text.write_str("mailto:");
    }
    for &ch in dest {
        let _ = text.write_char(ch);
    }
    text
}

/// First unescaped matching delimiter, skipping nested pairs.
pub(super) fn closing(chars: &[char], open: usize, close: char) -> Option<usize> {
    let mut depth = 1;
    let mut i = open + 1;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if c == chars[open] {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn link(chars: &[char], open: usize) -> Option<(&[char], &[char], usize)> {
    let close = closing(chars, open, ']')?;
    if chars.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = closing(chars, close + 1, ')')?;
    let dest = &chars[close + 2..end];
    let href = dest
        .split(|c| c.is_whitespace())
        .find(|s| !s.is_empty())
        .unwrap_or(&[]);
    let href = href
        .strip_prefix(&['<'])
        .and_then(|h| h.strip_suffix(&['>']))
        .unwrap_or(href);
    Some((&chars[open + 1..close], href, end + 1))
}

pub(super) fn autolink(chars: &[char], i: usize) -> Option<(&[char], bool, usize)> {
    let mut j = i + 1;
    while j < chars.len() && chars[j] != '>' {
        if chars[j].is_whitespace() || chars[j] == '<' {
            return None;
        }
        j += 1;
    }
    if j == chars.len() {
        return None;
    }
    let text = &chars[i + 1..j];
    let scheme = text.iter().position(|&c| c == ':').is_some_and(|len| {
        len > 0
            && text[..len]
                .iter()
                .all(|&c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    let email = text.iter().position(|&c| c == '@').is_some_and(|at| {
        let domain = &text[at + 1..];
        at > 0 && domain.contains(&'.') && !domain.starts_with(&['.']) && !domain.ends_with(&['.'])
    });
    (scheme || email).then_some((text, email, j + 1))
}

pub(super) fn lex<'a>(chars: &'a [char], mut emit: impl FnMut(Token<'a>)) {
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && chars.get(i + 1).is_some_and(char::is_ascii_punctuation) {
            emit(Token::Lit(chars[i + 1]));
            i += 2;
            continue;
        }
        if c == '`' {
            let len = chars[i..].iter().take_while(|&&c| c == '`').count();
            if let Some(close) = find_backtick_run(chars, i + len, len) {
                let raw = &chars[i + len..close];
                let code = if raw.len() >= 2
                    && raw.first() == Some(&' ')
                    && raw.last() == Some(&' ')
                    && raw.iter().any(|&c| c != ' ')
                {
                    &raw[1..raw.len() - 1]
                } else {
                    raw
                };
                emit(Token::Code(code));
                i = close + len;
            } else {
                for _ in 0..len {
                    emit(Token::Lit(c));
                }
                i += len;
            }
            continue;
        }
        let image = c == '!' && chars.get(i + 1) == Some(&'[');
        if image || c == '[' {
            if let Some((label, dest, next)) = link(chars, i + usize::from(image)) {
                if image {
                    emit(Token::Image(label));
                } else {
                    emit(Token::Link {
                        label,
                        dest,
                        email: false,
                    });
                }
                i = next;
                continue;
            }
        }
        if c == '<' {
            if let Some((label, email, next)) = autolink(chars, i) {
                emit(Token::Link {
                    label,
                    dest: label,
                    email,
                });
                i = next;
                continue;
            }
        }
        emit(if matches!(c, '*' | '_' | '~') {
            Token::Delim(c)
        } else {
            Token::Lit(c)
        });
        i += 1;
    }
}
