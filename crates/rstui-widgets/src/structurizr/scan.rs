//! Split brace-delimited lines without assigning a string to each token.
//! Backslash escapes and comments have the same meaning in compact and
//! multiline declarations.
use crate::inline_vec::InlineVec;
use rstui_core::InlineText;
use std::fmt::Write;

#[derive(Default, Clone, Copy)]
pub(super) enum Line {
    #[default]
    Open,
    Close,
    Words(usize, usize),
}

#[derive(Default)]
pub(super) struct Script {
    pub text: InlineText<8192>,
    pub lines: InlineVec<Line, 128>,
    pub ends: InlineVec<usize, 512>,
}

impl Script {
    pub(super) fn read(&mut self, src: &str) {
        let mut cur = InlineText::<1024>::default();
        let mut in_quote = false;
        let mut in_block = false;
        let mut chars = src.chars().peekable();
        while let Some(c) = chars.next() {
            if in_block {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    in_block = false;
                }
                continue;
            }
            if in_quote {
                cur.write_char(c).unwrap();
                if c == '\\' {
                    if let Some(&n) = chars.peek() {
                        cur.write_char(n).unwrap();
                        chars.next();
                    }
                } else if c == '"' {
                    in_quote = false;
                }
                continue;
            }
            match c {
                '"' => {
                    in_quote = true;
                    cur.write_char(c).unwrap();
                }
                '/' if chars.peek() == Some(&'/') => {
                    while chars.peek().is_some_and(|&n| n != '\n') {
                        chars.next();
                    }
                }
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    in_block = true;
                }
                '#' => {
                    while chars.peek().is_some_and(|&n| n != '\n') {
                        chars.next();
                    }
                }
                '{' | '}' => {
                    self.flush(&mut cur);
                    self.lines
                        .push(if c == '{' { Line::Open } else { Line::Close });
                }
                '\n' => self.flush(&mut cur),
                _ => cur.write_char(c).unwrap(),
            }
        }
        self.flush(&mut cur);
    }

    /// Splits one already comment-stripped line into whitespace-separated tokens,
    /// honouring `"quoted strings"` (with `\"`), per `structurizr-dsl`'s
    /// `Tokenizer`. A trailing `{` / lone `}` survive as their own tokens.
    fn flush(&mut self, line: &mut InlineText<1024>) {
        let start = self.ends.len();
        let cur = &mut self.text;
        let mut write = |n| self.ends.push(n);
        let text = line.trim();
        let mut quoted = false;
        let mut has = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if quoted {
                if c == '\\' && chars.peek() == Some(&'"') {
                    cur.write_char('"').unwrap();
                    chars.next();
                } else if c == '"' {
                    quoted = false;
                    write(cur.len());
                    has = false;
                } else {
                    cur.write_char(c).unwrap();
                }
            } else if c == '"' {
                quoted = true;
                has = true;
            } else if c.is_whitespace() {
                if has {
                    write(cur.len());
                    has = false;
                }
            } else {
                cur.write_char(c).unwrap();
                has = true;
            }
        }
        if has {
            write(cur.len());
        }
        if self.ends.len() != start {
            self.lines.push(Line::Words(start, self.ends.len()));
        }
        line.clear();
    }
}
