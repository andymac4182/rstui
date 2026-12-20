//! Copy borrowed text over OSC 52 and keep a bounded in-app selection.
//!
//! Call [`Osc52::copy`] in response to a user's copy gesture. Terminals
//! can ignore, prompt for or limit clipboard writes. A successful write
//! only confirms that the sequence was sent. Handle incoming text through
//! [`Event::Paste`](rstui_core::Event::Paste).
//!
//! ```
//! use rstui_crossterm::clipboard::{Clipboard, Osc52};
//! use std::fmt::Write;
//!
//! let mut clip = Clipboard::with_capacity(4096);
//! clip.try_write(|out| write!(out, "{}\t{}", "one", 2))?;
//! let mut bytes = Vec::new();
//! Osc52::Direct.write_to(&mut bytes, clip.text())?;
//! assert_eq!(bytes, b"\x1b]52;c;b25lCTI=\x07");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::fmt;
use std::io::{self, IsTerminal, Write};

/// How the terminal should receive an OSC 52 write. The caller selects
/// passthrough explicitly. Neither mode launches commands or reads a clipboard.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Osc52 {
    /// Send the sequence directly to the terminal or multiplexer.
    #[default]
    Direct,
    /// Wrap the sequence for a tmux session configured to allow passthrough.
    Tmux,
}

impl Osc52 {
    /// Send a nonempty selection to standard output if it is a terminal.
    /// Returns `Ok(false)` for empty selections and redirected output.
    /// Call between frames and outside any widget's render method.
    pub fn copy(self, text: &str) -> io::Result<bool> {
        if text.is_empty() || !io::stdout().is_terminal() {
            return Ok(false);
        }
        let mut out = io::stdout().lock();
        self.write_to(&mut out, text)?;
        out.flush()?;
        Ok(true)
    }

    /// Write one complete clipboard request to a caller-selected writer.
    /// This low-level method does not check for a TTY or flush. It also
    /// accepts an empty payload, which can clear a clipboard.
    ///
    /// Base64 encoding uses a fixed stack buffer. Only the supplied
    /// writer may allocate. Hold its lock across this call.
    pub fn write_to(self, out: &mut impl Write, text: &str) -> io::Result<()> {
        let (prefix, suffix): (&[u8], &[u8]) = match self {
            Self::Direct => (b"\x1b]52;c;", b"\x07"),
            Self::Tmux => (b"\x1bPtmux;\x1b\x1b]52;c;", b"\x07\x1b\\"),
        };
        // 3 KiB of input per block. Leave room for both control strings
        // so that most copies need just one write.
        let mut buf = [0u8; 4096 + 32];
        buf[..prefix.len()].copy_from_slice(prefix);
        let mut used = prefix.len();
        let mut input = text.as_bytes();
        loop {
            let (block, rest) = input.split_at(input.len().min(3072));
            let mut triples = block.chunks_exact(3);
            let encoded = triples.len() * 4;
            for (chunk, dest) in triples.by_ref().zip(buf[used..].chunks_exact_mut(4)) {
                dest.copy_from_slice(&encode(chunk[0], chunk[1], chunk[2]));
            }
            used += encoded;
            if rest.is_empty() {
                let tail = triples.remainder();
                if !tail.is_empty() {
                    let mut last = encode(tail[0], tail.get(1).copied().unwrap_or(0), 0);
                    last[tail.len() + 1..].fill(b'=');
                    buf[used..used + 4].copy_from_slice(&last);
                    used += 4;
                }
                buf[used..used + suffix.len()].copy_from_slice(suffix);
                return out.write_all(&buf[..used + suffix.len()]);
            }
            out.write_all(&buf[..used])?;
            used = 0;
            input = rest;
        }
    }
}

fn encode(a: u8, b: u8, c: u8) -> [u8; 4] {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    [
        B64[(a >> 2) as usize],
        B64[(((a & 3) << 4) | (b >> 4)) as usize],
        B64[(((b & 15) << 2) | (c >> 6)) as usize],
        B64[(c & 63) as usize],
    ]
}

/// Local selection and scratch space for an atomic copy. No terminal I/O.
/// Allocate once and reuse for table selections or generated text.
///
/// The two buffers each reserve the requested number of UTF-8 bytes.
/// Oversized or failed writes leave the last successful selection intact.
/// The buffers retain their contents in memory. Avoid using them for secrets.
pub struct Clipboard {
    current: String,
    scratch: String,
    limit: usize,
}

impl Clipboard {
    /// Reserve the local copy and staging buffer, with a hard byte limit on each.
    #[must_use]
    pub fn with_capacity(limit: usize) -> Self {
        Self {
            current: String::with_capacity(limit),
            scratch: String::with_capacity(limit),
            limit,
        }
    }

    /// Borrow the last successful copy, initially empty.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.current
    }

    /// Replace the selection if it fits. The limit counts bytes.
    pub fn set(&mut self, text: &str) -> fmt::Result {
        if text.len() > self.limit {
            return Err(fmt::Error);
        }
        self.current.clear();
        self.current.push_str(text);
        Ok(())
    }

    /// Format a selection without growing the buffers. On success return the
    /// formatter's result, such as the number of selected table cells.
    /// A write past the limit fails even if the formatter ignores the error.
    pub fn try_write<T>(
        &mut self,
        format: impl FnOnce(&mut ClipboardWriter<'_>) -> Result<T, fmt::Error>,
    ) -> Result<T, fmt::Error> {
        self.scratch.clear();
        let mut writer = ClipboardWriter {
            text: &mut self.scratch,
            limit: self.limit,
            failed: false,
        };
        let result = format(&mut writer)?;
        if writer.failed {
            return Err(fmt::Error);
        }
        std::mem::swap(&mut self.current, &mut self.scratch);
        Ok(result)
    }
}

/// Bounded destination for [`Clipboard::try_write`]. Use [`std::fmt::Write`].
pub struct ClipboardWriter<'a> {
    text: &'a mut String,
    limit: usize,
    failed: bool,
}

impl fmt::Write for ClipboardWriter<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.failed || s.len() > self.limit - self.text.len() {
            self.failed = true;
            return Err(fmt::Error);
        }
        self.text.push_str(s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn staged_writes_count_utf8_bytes_and_roll_back_without_growing() {
        let mut clip = Clipboard::with_capacity(6);
        clip.set("hello").unwrap();
        assert!(clip.set("👋👋").is_err());
        assert!(
            clip.try_write(|out| {
                out.write_str("long ")?;
                out.write_char('🐈')
            })
            .is_err()
        );
        assert!(
            clip.try_write(|out| {
                let _ = out.write_str("ignored");
                Ok(())
            })
            .is_err()
        );
        assert!(
            clip.try_write(|out| {
                out.write_str("drop")?;
                Err::<(), _>(fmt::Error)
            })
            .is_err()
        );
        assert_eq!(clip.text(), "hello");
        let count = clip
            .try_write(|out| {
                write!(out, "🏡\t{}", 3)?;
                Ok(2)
            })
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(clip.text(), "🏡\t3");
        clip.try_write(|out| out.write_str("again")).unwrap();
        assert_eq!(clip.text(), "again");
        clip.set("").unwrap();
        assert!(clip.text().is_empty());
        let mut empty = Clipboard::with_capacity(0);
        assert!(empty.try_write(|out| out.write_char('a')).is_err());
        empty.try_write(|out| out.write_str("")).unwrap();
    }

    #[test]
    fn exact_payload_for_all_tail_lengths_and_across_blocks() {
        for (s, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
            ("a\nb", "YQpi"),
            ("héllo", "aMOpbGxv"),
        ] {
            for repeats in [0, 1023, 1024, 2048] {
                let text = "foo".repeat(repeats) + s;
                let mut bytes = Vec::new();
                Osc52::Direct.write_to(&mut bytes, &text).unwrap();
                let payload = "Zm9v".repeat(repeats) + expected;
                assert_eq!(bytes, format!("\x1b]52;c;{payload}\x07").as_bytes());
            }
        }
    }

    #[test]
    fn write_all_handles_short_writes_and_propagates_errors() {
        struct ByteByByte(Vec<u8>);
        impl Write for ByteByByte {
            fn write(&mut self, s: &[u8]) -> io::Result<usize> {
                self.0.push(s[0]);
                Ok(1)
            }
            fn flush(&mut self) -> io::Result<()> {
                panic!("the caller controls flushing");
            }
        }
        let mut sink = ByteByByte(Vec::new());
        Osc52::Direct.write_to(&mut sink, "fo").unwrap();
        assert_eq!(sink.0, b"\x1b]52;c;Zm8=\x07");
        let mut bytes = [0; 4110];
        assert_eq!(
            Osc52::Direct
                .write_to(&mut bytes.as_mut_slice(), &"x".repeat(3200))
                .unwrap_err()
                .kind(),
            io::ErrorKind::WriteZero
        );
    }
}
