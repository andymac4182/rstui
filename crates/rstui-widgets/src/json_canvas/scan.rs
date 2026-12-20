//! A flat sequence of JSON values. Containers store their end index, so
//! looking up adjacent fields skips nested arrays and objects in one step.
//! Every decoded string is a slice of the same temporary UTF-8 buffer.
use super::{
    CanvasColor, Endpoint, Side,
    model::{Edge, Kind, Node},
};
use crate::inline_vec::InlineVec;
use rstui_core::InlineText;
use std::fmt::Write;

#[derive(Clone, Copy, Default)]
enum Atom {
    #[default]
    Other,
    Num(f64),
    Text(usize, usize),
    Array(usize),
    Object(usize),
}

#[derive(Default)]
pub(super) struct Document {
    atoms: InlineVec<Atom, 256>,
    text: InlineText<4096>,
}

#[derive(Clone, Copy)]
pub(super) struct Value<'a> {
    atoms: &'a [Atom],
    text: &'a str,
    at: usize,
}

impl Document {
    pub(super) fn read(&mut self, source: &str) -> Option<Value<'_>> {
        if !self.atoms.is_empty() {
            *self = Self::default();
        }
        let mut parser = Parser {
            s: source.as_bytes(),
            i: 0,
            doc: self,
        };
        parser.value(0)?;
        matches!(self.atoms.first(), Some(Atom::Object(_))).then(|| Value {
            atoms: &self.atoms,
            text: self.text.as_str(),
            at: 0,
        })
    }
}

impl<'a> Value<'a> {
    fn as_str(self) -> Option<&'a str> {
        match self.atoms[self.at] {
            Atom::Text(from, to) => Some(&self.text[from..to]),
            _ => None,
        }
    }

    fn as_i64(self) -> Option<i64> {
        match self.atoms[self.at] {
            #[allow(clippy::cast_possible_truncation)]
            Atom::Num(n) => Some(n as i64),
            _ => None,
        }
    }

    fn after(self) -> usize {
        match self.atoms[self.at] {
            Atom::Object(end) | Atom::Array(end) => end,
            _ => self.at + 1,
        }
    }

    fn get(self, key: &str) -> Option<Self> {
        let Atom::Object(end) = self.atoms[self.at] else {
            return None;
        };
        let mut field = Self {
            at: self.at + 1,
            ..self
        };
        while field.at < end {
            let value = Self {
                at: field.at + 1,
                ..self
            };
            if field.as_str() == Some(key) {
                return Some(value);
            }
            field.at = value.after();
        }
        None
    }

    fn array(self, key: &str) -> impl Iterator<Item = Self> {
        let mut array = self.get(key).unwrap_or(self);
        let end = match array.atoms[array.at] {
            Atom::Array(end) => end,
            _ => 0,
        };
        array.at += 1;
        std::iter::from_fn(move || {
            if array.at >= end {
                return None;
            }
            let item = array;
            array.at = item.after();
            Some(item)
        })
    }

    pub(super) fn nodes(self) -> impl Iterator<Item = Node<'a>> {
        self.array("nodes").filter_map(node_from)
    }
    pub(super) fn edges(self) -> impl Iterator<Item = Edge<'a>> {
        self.array("edges").filter_map(edge_from)
    }
}

struct Parser<'a, 'd> {
    s: &'a [u8],
    i: usize,
    doc: &'d mut Document,
}

impl Parser<'_, '_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn value(&mut self, depth: u8) -> Option<()> {
        if depth > 64 {
            return None;
        }
        self.ws();
        let value = match *self.s.get(self.i)? {
            b'{' => return self.container(depth, true),
            b'[' => return self.container(depth, false),
            b'"' => self.string()?,
            b't' if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Atom::Other
            }
            b'f' if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Atom::Other
            }
            b'n' if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Atom::Other
            }
            b'-' | b'0'..=b'9' => self.number()?,
            _ => return None,
        };
        self.doc.atoms.push(value);
        Some(())
    }

    fn container(&mut self, depth: u8, object: bool) -> Option<()> {
        self.i += 1;
        let at = self.doc.atoms.len();
        self.doc.atoms.push(Atom::Other);
        let close = if object { b'}' } else { b']' };
        loop {
            self.ws();
            let c = *self.s.get(self.i)?;
            if c == close {
                self.i += 1;
                let end = self.doc.atoms.len();
                self.doc.atoms[at] = if object {
                    Atom::Object(end)
                } else {
                    Atom::Array(end)
                };
                return Some(());
            }
            if c == b',' {
                self.i += 1;
                continue;
            }
            if object {
                if c != b'"' {
                    return None;
                }
                let key = self.string()?;
                self.doc.atoms.push(key);
                self.ws();
                if self.s.get(self.i)? != &b':' {
                    return None;
                }
                self.i += 1;
            }
            self.value(depth + 1)?;
        }
    }
    fn string(&mut self) -> Option<Atom> {
        self.i += 1; // opening "
        let out = &mut self.doc.text;
        let start = out.len();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return Some(Atom::Text(start, out.len())),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'"' => out.write_char('"').ok()?,
                        b'\\' => out.write_char('\\').ok()?,
                        b'/' => out.write_char('/').ok()?,
                        b'n' => out.write_char('\n').ok()?,
                        b't' => out.write_char('\t').ok()?,
                        b'r' => out.write_char('\r').ok()?,
                        b'b' => out.write_char('\u{8}').ok()?,
                        b'f' => out.write_char('\u{c}').ok()?,
                        b'u' => {
                            let hex = self.s.get(self.i..self.i + 4)?;
                            let cp =
                                u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                            self.i += 4;
                            out.write_char(char::from_u32(cp).unwrap_or('\u{fffd}'))
                                .ok()?;
                        }
                        _ => return None,
                    }
                }
                // A raw UTF-8 byte: re-decode from the input so multibyte
                // characters survive intact.
                _ => {
                    let start = self.i - 1;
                    while self.i < self.s.len() && self.s[self.i] != b'"' && self.s[self.i] != b'\\'
                    {
                        self.i += 1;
                    }
                    out.write_str(std::str::from_utf8(&self.s[start..self.i]).ok()?)
                        .ok()?;
                }
            }
        }
    }

    fn number(&mut self) -> Option<Atom> {
        let start = self.i;
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        while self.i < self.s.len()
            && matches!(
                self.s[self.i],
                b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
            )
        {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse::<f64>()
            .ok()
            .map(Atom::Num)
    }
}
fn node_from(v: Value<'_>) -> Option<Node<'_>> {
    let id = v.get("id")?.as_str()?;
    let ty = v.get("type")?.as_str()?;
    let kind = match ty {
        "text" => Kind::Text(v.get("text")?.as_str()?),
        "file" => Kind::File {
            file: v.get("file")?.as_str()?,
            subpath: v.get("subpath").and_then(Value::as_str),
        },
        "link" => Kind::Link(v.get("url")?.as_str()?),
        "group" => Kind::Group {
            label: v.get("label").and_then(Value::as_str),
        },
        _ => return None,
    };
    Some(Node {
        id,
        kind,
        x: v.get("x")?.as_i64()?,
        y: v.get("y")?.as_i64()?,
        width: v.get("width")?.as_i64()?.max(1),
        height: v.get("height")?.as_i64()?.max(1),
        color: v
            .get("color")
            .and_then(Value::as_str)
            .and_then(CanvasColor::parse),
    })
}

fn edge_from(v: Value<'_>) -> Option<Edge<'_>> {
    let end = |k: &str, default: Endpoint| match v.get(k).and_then(Value::as_str) {
        Some("arrow") => Endpoint::Arrow,
        Some("none") => Endpoint::None,
        _ => default,
    };
    Some(Edge {
        id: v.get("id")?.as_str()?,
        from_node: v.get("fromNode")?.as_str()?,
        from_side: v
            .get("fromSide")
            .and_then(Value::as_str)
            .and_then(Side::parse),
        from_end: end("fromEnd", Endpoint::None),
        to_node: v.get("toNode")?.as_str()?,
        to_side: v
            .get("toSide")
            .and_then(Value::as_str)
            .and_then(Side::parse),
        to_end: end("toEnd", Endpoint::Arrow),
        color: v
            .get("color")
            .and_then(Value::as_str)
            .and_then(CanvasColor::parse),
        label: v.get("label").and_then(Value::as_str),
    })
}
