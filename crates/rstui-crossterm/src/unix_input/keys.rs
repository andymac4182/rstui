//! Key encodings used by the terminal lifecycle, normalized to the
//! crossterm vocabulary before the shared rstui conversion. Only modifiers
//! and functional keys that survive that conversion are represented here.
//! <https://sw.kovidgoyal.net/kitty/keyboard-protocol/>

use super::decode::decimal;
use crossterm::event::{Event, KeyCode as Code, KeyEvent, KeyEventKind, KeyModifiers as Mods};

pub(super) fn plain(ch: char, alt: bool) -> Event {
    let mut mods = if alt { Mods::ALT } else { Mods::NONE };
    let code = match ch {
        '\r' => Code::Enter,
        '\t' => Code::Tab,
        '\x7f' => Code::Backspace,
        '\x1b' => Code::Esc,
        '\0'..='\x1f' => {
            mods |= Mods::CONTROL;
            // Raw-mode LF is Ctrl+J. Match the crossterm spellings of
            // NUL and the four ASCII separators (Ctrl+4 through Ctrl+7).
            Code::Char(match ch {
                '\0' => ' ',
                '\x01'..='\x1a' => char::from(ch as u8 + b'a' - 1),
                _ => char::from(ch as u8 - 28 + b'4'),
            })
        }
        _ => {
            if ch.is_uppercase() {
                mods |= Mods::SHIFT;
            }
            Code::Char(ch)
        }
    };
    Event::Key(KeyEvent::new(code, mods))
}

fn enhanced(n: u32, mods: Mods) -> Option<Code> {
    Some(match n {
        9 if mods.contains(Mods::SHIFT) => Code::BackTab,
        9 => Code::Tab,
        13 | 57414 => Code::Enter,
        27 => Code::Esc,
        127 => Code::Backspace,
        57364..=57398 => Code::F((n - 57363) as u8),
        57399..=57408 => Code::Char(char::from(b'0' + (n - 57399) as u8)),
        57409..=57413 => Code::Char(char::from(b"./*-+"[(n - 57409) as usize])),
        57415 => Code::Char('='),
        57416 => Code::Char(','),
        57417 => Code::Left,
        57418 => Code::Right,
        57419 => Code::Up,
        57420 => Code::Down,
        57421 => Code::PageUp,
        57422 => Code::PageDown,
        57423 => Code::Home,
        57424 => Code::End,
        57425 => Code::Insert,
        57426 => Code::Delete,
        // Reserved lock, media and modifier keys have no rstui event.
        57358..=57363 | 57427..=57454 => return None,
        _ => Code::Char(char::from_u32(n)?),
    })
}

fn numbered(n: u32) -> Option<Code> {
    Some(match n {
        1 | 7 => Code::Home,
        2 => Code::Insert,
        3 => Code::Delete,
        4 | 8 => Code::End,
        5 => Code::PageUp,
        6 => Code::PageDown,
        11..=15 => Code::F((n - 10) as u8),
        17..=21 => Code::F((n - 11) as u8),
        23..=26 => Code::F((n - 12) as u8),
        28..=29 => Code::F((n - 15) as u8),
        31..=34 => Code::F((n - 17) as u8),
        _ => return None,
    })
}

fn modifiers(raw: &[u8]) -> Option<(Mods, KeyEventKind)> {
    let mut fields = raw.split(|b| *b == b':');
    let mask = match fields.next()? {
        b"" => 0,
        bytes => u8::try_from(decimal(bytes)?.checked_sub(1)?).ok()?,
    };
    let kind = match fields.next() {
        None | Some(b"1") => KeyEventKind::Press,
        Some(b"2") => KeyEventKind::Repeat,
        Some(b"3") => KeyEventKind::Release,
        _ => return None,
    };
    if fields.next().is_some() {
        return None;
    }
    let mut mods = Mods::NONE;
    if mask & 1 != 0 {
        mods |= Mods::SHIFT;
    }
    if mask & 2 != 0 {
        mods |= Mods::ALT;
    }
    if mask & 4 != 0 {
        mods |= Mods::CONTROL;
    }
    if mask & 8 != 0 {
        mods |= Mods::SUPER;
    }
    Some((mods, kind))
}

pub(super) fn sequence(args: &[u8], end: u8) -> Option<Event> {
    let mut params = args.split(|b| *b == b';');
    let base = params.next()?;
    let parameter = params.next();
    // Some emulators omit "1;" before the modifier on an arrow key.
    let short = parameter.is_none()
        && base.len() == 1
        && matches!(end, b'A'..=b'D' | b'F' | b'H' | b'P' | b'Q' | b'S');
    let (mut mods, kind) = modifiers(if short {
        base
    } else {
        parameter.unwrap_or_default()
    })?;
    let extra = params.next();
    if params.next().is_some() {
        return None;
    }
    let code = match end {
        b'u' => {
            let mut alternatives = base.split(|b| *b == b':');
            let mut code = enhanced(decimal(alternatives.next()?)?, mods)?;
            // The alternate shifted character already includes Shift.
            // The base layout and associated text do not generate extra keys.
            if let Some(shifted) = alternatives.next().filter(|s| !s.is_empty()) {
                let ch = char::from_u32(decimal(shifted)?)?;
                if mods.contains(Mods::SHIFT) && matches!(code, Code::Char(_)) {
                    mods.remove(Mods::SHIFT);
                    code = Code::Char(ch);
                }
            }
            code
        }
        b'~' if base == b"27" => enhanced(decimal(extra?)?, mods)?, // modifyOtherKeys
        _ if extra.is_some() => return None,
        b'~' => numbered(decimal(base)?)?,
        _ if !short && !matches!(base, b"" | b"1") => return None,
        b'A' => Code::Up,
        b'B' => Code::Down,
        b'C' => Code::Right,
        b'D' => Code::Left,
        b'H' => Code::Home,
        b'F' => Code::End,
        // CSI row;col R is a cursor position response.
        b'R' if !args.is_empty() => return None,
        b'P'..=b'S' => Code::F(end - b'P' + 1),
        b'Z' => {
            mods |= Mods::SHIFT;
            Code::BackTab
        }
        _ => return None,
    };
    Some(Event::Key(KeyEvent::new_with_kind(code, mods, kind)))
}
