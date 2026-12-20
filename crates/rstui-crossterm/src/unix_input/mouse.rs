//! Xterm mouse reporting. SGR carries the released button explicitly.
//! <https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-Mouse-Tracking>

use super::decode::decimal;
use crossterm::event::{
    Event, KeyModifiers as Mods, MouseButton as Button, MouseEvent, MouseEventKind as Kind,
};

fn mouse(cb: u8, x: u16, y: u16, release: bool) -> Option<Event> {
    let kind = match cb & 0xe3 {
        0..=2 | 32..=34 => {
            let button = [Button::Left, Button::Middle, Button::Right][usize::from(cb & 3)];
            if release {
                Kind::Up(button)
            } else if cb & 32 != 0 {
                Kind::Drag(button)
            } else {
                Kind::Down(button)
            }
        }
        3 => Kind::Up(Button::Left),
        35 | 96 | 97 => Kind::Moved,
        64 => Kind::ScrollUp,
        65 => Kind::ScrollDown,
        66 => Kind::ScrollLeft,
        67 => Kind::ScrollRight,
        _ => return None,
    };
    let mut modifiers = Mods::NONE;
    if cb & 4 != 0 {
        modifiers |= Mods::SHIFT;
    }
    if cb & 8 != 0 {
        modifiers |= Mods::ALT;
    }
    if cb & 16 != 0 {
        modifiers |= Mods::CONTROL;
    }
    Some(Event::Mouse(MouseEvent {
        kind,
        column: x.checked_sub(1)?,
        row: y.checked_sub(1)?,
        modifiers,
    }))
}

pub(super) fn legacy(cb: u8, x: u8, y: u8) -> Option<Event> {
    mouse(
        cb.checked_sub(32)?,
        u16::from(x.checked_sub(32)?),
        u16::from(y.checked_sub(32)?),
        false,
    )
}

pub(super) fn coordinates(bytes: &[u8], release: bool) -> Option<Event> {
    let (offset, bytes) = if let Some(sgr) = bytes.strip_prefix(b"<") {
        (0, sgr)
    } else if !release {
        // rxvt adds the same offset to the button as the legacy format.
        (32, bytes)
    } else {
        return None;
    };
    let mut fields = bytes.split(|b| *b == b';');
    let cb = u8::try_from(decimal(fields.next()?)?.checked_sub(offset)?).ok()?;
    let x = u16::try_from(decimal(fields.next()?)?).ok()?;
    let y = u16::try_from(decimal(fields.next()?)?).ok()?;
    if fields.next().is_some() {
        return None;
    }
    mouse(cb, x, y, release)
}
