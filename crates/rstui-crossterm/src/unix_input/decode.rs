//! Streaming Unix input. Keep a suffix across reads, including a single
//! Escape. Only a delivered bracketed paste needs owned storage.
use super::{keys, mouse};
use crossterm::event::Event;
use std::time::{Duration, Instant};

const ESC: u8 = 27;
const PASTE_END: &[u8] = b"\x1b[201~";
pub(super) const ESC_GRACE: Duration = Duration::from_micros(500);
const CAP: usize = 4096;
const MAX_CSI: usize = 256;

pub(super) struct Decoder {
    bytes: [u8; CAP],
    start: usize,
    end: usize,
    until: Option<Instant>,
    pub(super) grace: Duration,
    paste: Option<Vec<u8>>,
    discard: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            bytes: [0; CAP],
            start: 0,
            end: 0,
            until: None,
            grace: ESC_GRACE,
            paste: None,
            discard: false,
        }
    }
}

// Never include raw input, including pastes, in Debug output.
impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder").finish_non_exhaustive()
    }
}

impl Decoder {
    // Only called after exhausting the current read. A split UTF-8 code
    // point, a short control prefix or a partial paste terminator can remain.
    pub(super) fn spare(&mut self) -> &mut [u8] {
        if self.start == self.end {
            self.end = 0;
        } else if self.start != 0 {
            self.bytes.copy_within(self.start..self.end, 0);
            self.end -= self.start;
        }
        self.start = 0;
        debug_assert!(self.end < CAP);
        &mut self.bytes[self.end..]
    }

    pub(super) fn advance(&mut self, count: usize) {
        self.end += count;
        if count != 0 {
            self.until = None;
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.until
    }

    pub(super) fn escape(&mut self) -> Option<Event> {
        self.until.take()?;
        self.start += 1;
        Some(keys::plain('\x1b', false))
    }

    pub(super) fn pop(&mut self) -> Option<Event> {
        while self.start < self.end {
            let bytes = &self.bytes[self.start..self.end];
            if let Some(text) = &mut self.paste {
                // Never interpret control characters inside the paste.
                // Retain at most five bytes when the marker straddles reads.
                if bytes[0] == ESC {
                    if bytes.starts_with(PASTE_END) {
                        self.start += PASTE_END.len();
                        let bytes = self.paste.take().unwrap();
                        let s = String::from_utf8(bytes)
                            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                        return Some(Event::Paste(s));
                    }
                    if PASTE_END.starts_with(bytes) {
                        return None;
                    }
                }
                let n = bytes[1..]
                    .iter()
                    .position(|&b| b == ESC)
                    .map_or(bytes.len(), |i| i + 1);
                text.extend_from_slice(&bytes[..n]);
                self.start += n;
                continue;
            }
            if self.discard {
                // Oversized CSI. Never turn its tail into app shortcuts.
                let b = bytes[0];
                self.discard = (0x20..=0x3f).contains(&b);
                if b != ESC {
                    self.start += 1;
                }
                continue;
            }
            match parse(bytes)? {
                Item::Report(n, event) => {
                    self.start += n;
                    if event.is_some() {
                        return event;
                    }
                }
                Item::Escape => {
                    self.until
                        .get_or_insert_with(|| Instant::now() + self.grace);
                    return None;
                }
                Item::Paste(n) => {
                    self.start += n;
                    self.paste = Some(Vec::new());
                }
                Item::TooLong => {
                    self.start += MAX_CSI;
                    self.discard = true;
                }
            }
        }
        None
    }
}

enum Item {
    Report(usize, Option<Event>),
    Escape,
    Paste(usize),
    TooLong,
}

pub(super) fn decimal(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0u32, |value, &b| {
        let digit = b.wrapping_sub(b'0');
        if digit > 9 {
            return None;
        }
        value.checked_mul(10)?.checked_add(u32::from(digit))
    })
}

fn parse(bytes: &[u8]) -> Option<Item> {
    let alt = match bytes {
        [ESC] => return Some(Item::Escape),
        [ESC, ESC, ..] => return Some(Item::Report(1, Some(keys::plain('\x1b', false)))),
        [ESC, b'[' | b'O', ..] => return control(bytes),
        [ESC, ..] => true,
        _ => false,
    };
    let prefix = usize::from(alt);
    let raw = &bytes[prefix..];
    let width = match raw[0] {
        0..=127 => {
            return Some(Item::Report(
                1 + prefix,
                Some(keys::plain(char::from(raw[0]), alt)),
            ));
        }
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Some(Item::Report(1 + prefix, None)),
    };
    match std::str::from_utf8(&raw[..width.min(raw.len())]) {
        Ok(text) => Some(Item::Report(
            width + prefix,
            Some(keys::plain(text.chars().next()?, alt)),
        )),
        Err(error) => Some(Item::Report(prefix + error.error_len()?, None)),
    }
}

fn control(bytes: &[u8]) -> Option<Item> {
    let csi = bytes[1] == b'[';
    if csi {
        match *bytes.get(2)? {
            b'M' => {
                let fields = bytes.get(3..6)?;
                return Some(Item::Report(
                    6,
                    mouse::legacy(fields[0], fields[1], fields[2]),
                ));
            }
            b'[' => {
                let last = *bytes.get(3)?;
                let event = if (b'A'..=b'E').contains(&last) {
                    keys::sequence(&[b'1', b'1' + (last - b'A')], b'~')
                } else {
                    None
                };
                return Some(Item::Report(4, event));
            }
            _ => {}
        }
    }
    for (i, &byte) in bytes.iter().enumerate().take(MAX_CSI).skip(2) {
        match byte {
            0x20..=0x3f => {}
            0x40..=0x7e => {
                let args = &bytes[2..i];
                let event = match (csi, args, byte) {
                    (true, b"200", b'~') => return Some(Item::Paste(i + 1)),
                    (true, b"", b'I') => Some(Event::FocusGained),
                    (true, b"", b'O') => Some(Event::FocusLost),
                    (true, _, b'M' | b'm') => mouse::coordinates(args, byte == b'm'),
                    _ => keys::sequence(args, byte),
                };
                return Some(Item::Report(i + 1, event));
            }
            _ => return Some(Item::Report(i, None)),
        }
    }
    (bytes.len() >= MAX_CSI).then_some(Item::TooLong)
}
