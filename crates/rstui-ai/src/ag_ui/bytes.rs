//! Bounded framing for one connection. Feed bytes before doing any UTF-8
//! conversion. In particular, a read may split a Unicode character, a JSON
//! escape or even the CR and LF of one line ending.
use super::{Error, Framing};

pub(super) struct Decoder {
    kind: Framing,
    max: usize,
    line: Vec<u8>,
    data: Vec<u8>,
    id: Vec<u8>,
    first: bool,
    cr: bool,
}

impl Decoder {
    pub(super) fn new(kind: Framing, max: usize) -> Self {
        Self {
            kind,
            max,
            line: Vec::new(),
            data: Vec::new(),
            id: Vec::new(),
            first: true,
            cr: false,
        }
    }
    pub(super) fn reset(&mut self, kind: Framing) {
        self.kind = kind;
        self.line.clear();
        self.data.clear();
        self.id.clear();
        self.first = true;
        self.cr = false;
    }

    pub(super) fn feed(
        &mut self,
        bytes: &[u8],
        eof: bool,
        mut event: impl FnMut(Option<&str>, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        for &b in bytes {
            let cr = std::mem::take(&mut self.cr);
            if cr && b == b'\n' {
                continue;
            }
            if b == b'\n' || b == b'\r' {
                self.cr = b == b'\r';
                self.end_line(&mut event)?;
                continue;
            }
            if self.line.len() >= self.max {
                return Err(Error::Limit);
            }
            self.line.push(b);
        }
        if eof {
            if !self.line.is_empty() {
                self.end_line(&mut event)?;
            }
            // SSE dispatch needs an empty line. A cut-off event must never
            // turn a partial response into a completed action.
            if !self.data.is_empty() {
                return Err(Error::Incomplete);
            }
        }
        Ok(())
    }

    fn end_line(
        &mut self,
        event: &mut impl FnMut(Option<&str>, &[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut line = self.line.as_slice();
        if std::mem::take(&mut self.first) {
            line = line.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(line);
        }
        if self.kind == Framing::Ndjson {
            if !line.iter().all(u8::is_ascii_whitespace) {
                event(None, line)?;
            }
        } else if line.is_empty() {
            if let Some(body) = self.data.strip_suffix(b"\n") {
                let id = std::str::from_utf8(&self.id).map_err(|_| Error::Malformed)?;
                if !body.is_empty() && body != b"[DONE]" {
                    event((!id.is_empty()).then_some(id), body)?;
                }
            }
            // An explicitly supplied id identifies this record. Do not
            // suppress later id-less deltas that share a reconnect cursor.
            self.id.clear();
            self.data.clear();
        } else if !line.starts_with(b":") {
            let (field, value) = match line.iter().position(|&b| b == b':') {
                Some(i) => {
                    let rest = &line[i + 1..];
                    (&line[..i], rest.strip_prefix(b" ").unwrap_or(rest))
                }
                None => (line, &[][..]),
            };
            match field {
                b"data" => {
                    if self.data.len().saturating_add(value.len()) > self.max {
                        return Err(Error::Limit);
                    }
                    self.data.extend_from_slice(value);
                    self.data.push(b'\n');
                }
                b"id" if !value.contains(&0) => {
                    self.id.clear();
                    self.id.extend_from_slice(value);
                }
                _ => {}
            }
        }
        self.line.clear();
        Ok(())
    }
}
