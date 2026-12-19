//! Incremental JSON Lines (NDJSON) for files, pipes and HTTP responses.
//!
//! ```
//! use rstui_data::JsonLines;
//! let mut input = JsonLines::new(&b"\"first\"\n\"second\"\r\n"[..], 256);
//! // Each string borrows the reusable line buffer until the next read.
//! while let Some(label) = input.read::<&str>()? {
//!     assert!(!label.is_empty());
//! }
//! assert_eq!(input.line_number(), 2);
//! # Ok::<(), rstui_data::DataError>(())
//! ```

use crate::DataError;
use serde::Deserialize;
use std::io::{BufRead, Read};

/// A blocking reader for use on a worker. Holds one reusable record buffer.
/// LF and CRLF delimiters are excluded from the line limit and included in
/// the optional total byte limit. Blank lines are skipped.
pub struct JsonLines<R> {
    reader: R,
    line: Vec<u8>,
    max_line: usize,
    max_total: usize,
    consumed: usize,
    number: usize,
    done: bool,
}

impl<R: BufRead> JsonLines<R> {
    /// Wrap a buffered reader, setting the maximum encoded size of one line.
    #[must_use]
    pub fn new(reader: R, max_line: usize) -> Self {
        Self {
            reader,
            line: Vec::new(),
            max_line,
            max_total: usize::MAX,
            consumed: 0,
            number: 0,
            done: false,
        }
    }

    /// Apply a budget to the entire input including blank lines and delimiters.
    #[must_use]
    pub fn with_total_limit(mut self, bytes: usize) -> Self {
        self.max_total = bytes;
        self
    }

    /// Current physical line number, starting at one. Zero before the first read.
    #[must_use]
    pub fn line_number(&self) -> usize {
        self.number
    }

    /// Decode one record. Use an owned type to move a record into a feed.
    /// A JSON error consumes just that line. An I/O or limit error ends the
    /// stream to avoid interpreting part of a rejected record as a new one.
    pub fn read<'a, T: Deserialize<'a>>(&'a mut self) -> Result<Option<T>, DataError> {
        while !self.done {
            self.line.clear();
            // Take one more than the total budget to distinguish exact EOF
            // from overflow, and allow two bytes for a CRLF delimiter.
            let left = self.max_total.saturating_sub(self.consumed);
            let cap = left.saturating_add(1).min(self.max_line.saturating_add(2));
            self.done = true;
            let bytes = self
                .reader
                .by_ref()
                .take(cap as u64)
                .read_until(b'\n', &mut self.line)?;
            if bytes == 0 {
                break;
            }
            self.number = self.number.saturating_add(1);
            if bytes > left {
                return Err(DataError::TooLarge {
                    limit: self.max_total,
                });
            }
            self.consumed += bytes;
            if self.line.last() == Some(&b'\n') {
                self.line.pop();
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
            }
            if self.line.len() > self.max_line {
                return Err(DataError::TooLarge {
                    limit: self.max_line,
                });
            }
            self.done = false;
            if self.line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            return Ok(Some(serde_json::from_slice(&self.line)?));
        }
        Ok(None)
    }
}
