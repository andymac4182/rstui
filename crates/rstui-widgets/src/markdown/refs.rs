//! Shared reference and HTML processing for owned and borrowed Markdown.
use super::tokens::autolink;
use super::{extensions, fence_close, fence_open, find_backtick_run};
use crate::inline_vec::InlineVec;
use rstui_core::InlineText;
use std::fmt::Write;

pub(super) type Key = InlineText<96>;
pub(super) type Destination = InlineText<192>;

pub(super) fn normalized(label: impl Iterator<Item = char>) -> Key {
    let mut key = Key::default();
    let mut space = false;
    for c in label {
        if c.is_whitespace() {
            space = !key.is_empty();
            continue;
        }
        if space {
            let _ = key.write_char(' ');
            space = false;
        }
        let _ = key.write_char(c);
    }
    // str::to_lowercase handles the context-sensitive Greek final sigma.
    if key.contains('Σ') {
        return key.to_lowercase().into();
    }
    let mut folded = Key::default();
    for c in key.chars().flat_map(char::to_lowercase) {
        let _ = folded.write_char(c);
    }
    folded
}

fn definition(line: &str) -> Option<(&str, &str)> {
    let s = line.trim_start();
    if line.len() - s.len() > 3 {
        return None;
    }
    let text = s.strip_prefix('[')?;
    let mut indices = text.char_indices();
    let end = loop {
        let (i, c) = indices.next()?;
        match c {
            '\\' => {
                indices.next()?;
            }
            ']' => break i,
            _ => {}
        }
    };
    let label = &text[..end];
    if label.trim().is_empty() {
        return None;
    }
    let dest = text[end + 1..]
        .strip_prefix(':')?
        .split_whitespace()
        .next()?;
    let dest = dest
        .strip_prefix('<')
        .and_then(|d| d.strip_suffix('>'))
        .unwrap_or(dest);
    (!dest.is_empty()).then_some((label, dest))
}

/// Replace removed declarations with blank lines to keep source positions.
pub(super) fn collect<'a>(
    src: &'a str,
    mut keep: impl FnMut(&'a str),
    mut define: impl FnMut(Key, Destination),
) {
    let skip = extensions::frontmatter(src).map_or(0, |f| f.lines);
    let mut fence = None;
    for (i, raw) in src.split('\n').enumerate() {
        if i < skip {
            keep("");
            continue;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim_start();
        match fence {
            Some(f) if fence_close(trimmed, f) => fence = None,
            Some(_) => {}
            None => {
                if let Some((f, _)) = fence_open(trimmed) {
                    fence = Some(f);
                } else if let Some((label, _)) = extensions::footnote(line) {
                    let id = normalized(label.chars());
                    define(
                        Key::new(format_args!("^{id}")),
                        Destination::new(format_args!("#fn:{id}")),
                    );
                } else if let Some((label, dest)) = definition(line) {
                    define(normalized(label.chars()), dest.into());
                    keep("");
                    continue;
                }
            }
        }
        keep(line);
    }
}

/// A single preprocessing pass over delimited code, escaped punctuation
/// and plain text. Expand references before mapping HTML and entities.
fn transform(chars: &[char], mut special: impl FnMut(usize, &mut Chars) -> Option<usize>) -> Chars {
    let mut out = Chars::default();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '`' {
            let fence = chars[i..].iter().take_while(|&&x| x == '`').count();
            if let Some(close) = find_backtick_run(chars, i + fence, fence) {
                out.extend(chars[i..close + fence].iter().copied());
                i = close + fence;
                continue;
            }
        }
        if c == '\\' && i + 1 < chars.len() {
            out.push(c);
            out.push(chars[i + 1]);
            i += 2;
        } else if let Some(next) = special(i, &mut out) {
            i = next;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

pub(super) type Chars = InlineVec<char, 512>;

pub(super) fn prepare<'a>(
    text: &str,
    has_defs: bool,
    lookup: impl Fn(&str) -> Option<&'a str>,
) -> Chars {
    let mut chars: Chars = text.chars().collect();
    if has_defs && text.contains('[') {
        chars = transform(&chars, |i, out| {
            let bang = chars[i] == '!' && chars.get(i + 1) == Some(&'[');
            if chars[i] != '[' && !bang {
                return None;
            }
            let (label, reference, next) = scan_reference(&chars, i + usize::from(bang))?;
            let key = normalized(
                if reference.is_empty() {
                    label
                } else {
                    reference
                }
                .iter()
                .copied(),
            );
            let dest = lookup(&key)?;
            if bang {
                out.push('!');
            }
            out.push('[');
            out.extend(label.iter().copied());
            out.push(']');
            out.push('(');
            out.extend(dest.chars());
            out.push(')');
            Some(next)
        });
    }
    if !chars.iter().any(|&c| c == '<' || c == '&') {
        return chars;
    }
    transform(&chars, |i, out| {
        if chars[i] == '&' {
            let (ch, len) = decode_entity(&chars, i)?;
            out.push(ch);
            return Some(i + len);
        }
        if chars[i] != '<' || autolink(&chars, i).is_some() {
            return None;
        }
        if chars[i..].starts_with(&['<', '!', '-', '-']) {
            let rest = &chars[i + 4..];
            return Some(
                rest.windows(3)
                    .position(|s| s == ['-', '-', '>'])
                    .map_or(chars.len(), |j| i + 4 + j + 3),
            );
        }
        let (replacement, len) = map_html_tag(&chars, i)?;
        out.extend(replacement.chars());
        Some(i + len)
    })
}

fn scan_reference(chars: &[char], open: usize) -> Option<(&[char], &[char], usize)> {
    use super::tokens::closing;
    let j = closing(chars, open, ']')?;
    let text = &chars[open + 1..j];
    match chars.get(j + 1) {
        Some('(') => None,
        Some('[') => {
            let k = closing(chars, j + 1, ']')?;
            Some((text, &chars[j + 2..k], k + 1))
        }
        _ => Some((text, &[], j + 1)),
    }
}

fn decode_entity(chars: &[char], i: usize) -> Option<(char, usize)> {
    let n = chars.len();
    let semi = (i + 1..n.min(i + 33)).find(|&k| chars[k] == ';')?;
    let mut body = InlineText::<128>::default();
    for &c in &chars[i + 1..semi] {
        let _ = body.write_char(c);
    }
    let len = semi - i + 1;
    if let Some(num) = body.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        let ch = char::from_u32(code)?;
        return Some((ch, len));
    }
    let decoded = match body.as_str() {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00a0}",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "laquo" => "«",
        "raquo" => "»",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "deg" => "°",
        "plusmn" => "±",
        "times" => "×",
        "divide" => "÷",
        "micro" => "µ",
        "para" => "¶",
        "sect" => "§",
        "middot" => "·",
        "bull" => "•",
        "dagger" => "†",
        "Dagger" => "‡",
        "frac12" => "½",
        "frac14" => "¼",
        "frac34" => "¾",
        "sup2" => "²",
        "sup3" => "³",
        "larr" => "←",
        "rarr" => "→",
        "uarr" => "↑",
        "darr" => "↓",
        "harr" => "↔",
        "infin" => "∞",
        "ne" => "≠",
        "le" => "≤",
        "ge" => "≥",
        "equiv" => "≡",
        "asymp" => "≈",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "check" => "✓",
        "cross" => "✗",
        "star" => "★",
        "hearts" => "♥",
        _ => return None,
    };
    Some((decoded.chars().next()?, len))
}

/// Maps an HTML tag beginning at `chars[i] == '<'` to its markdown
/// replacement (`""` strips an unrecognised but well-formed tag, keeping its
/// inner text). Returns the replacement and `char`s consumed, or `None` if
/// this is not a well-formed tag (then `<` is a literal).
fn map_html_tag(chars: &[char], i: usize) -> Option<(&'static str, usize)> {
    let n = chars.len();
    let mut j = i + 1;
    if j < n && chars[j] == '/' {
        j += 1;
    }
    let name_start = j;
    while j < n && chars[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == name_start {
        return None; // `<` not followed by a tag name
    }
    let mut name = InlineText::<8>::default();
    for &c in chars[name_start..j].iter().take(7) {
        let _ = name.write_char(c.to_ascii_lowercase());
    }
    // Skip to the closing `>` (attributes/`/` are ignored).
    let close = (j..n).find(|&k| chars[k] == '>')?;
    let len = close - i + 1;
    let repl = match name.as_str() {
        "b" | "strong" => "**",
        "i" | "em" => "*",
        "code" => "`",
        "br" => "\n",
        _ => "",
    };
    Some((repl, len))
}
