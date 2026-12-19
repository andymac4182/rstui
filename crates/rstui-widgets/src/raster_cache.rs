//! Cache only the glyphs and style patches a diagram paints. Never retain
//! or overwrite unrelated content under a transparent diagram, even when
//! the background scrolls or the clip changes.

use std::cell::RefCell;
use std::collections::VecDeque;

use rstui_core::{Buffer, Position, Rect, Style};

use crate::RenderCache;

const MAX_ENTRIES: usize = 96;
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(crate) trait Target {
    fn set_cell(&mut self, pos: Position, ch: char, style: Style);

    fn set_str(&mut self, mut pos: Position, text: &str, style: Style) {
        for ch in text.chars() {
            self.set_cell(pos, ch, style);
            pos.x = pos.x.saturating_add(1);
        }
    }
}

impl Target for Buffer {
    fn set_cell(&mut self, pos: Position, ch: char, style: Style) {
        Buffer::set_cell(self, pos, ch, style);
    }
}

struct Stroke {
    pos: Position,
    ch: char,
    style: Style,
}

impl Target for Vec<Stroke> {
    fn set_cell(&mut self, pos: Position, ch: char, style: Style) {
        self.push(Stroke { pos, ch, style });
    }
}

fn replay(strokes: &[Stroke], buf: &mut Buffer) {
    for stroke in strokes {
        buf.set_cell(stroke.pos, stroke.ch, stroke.style);
    }
}

struct Entry<P, K> {
    source: Box<str>,
    parsed: Option<P>,
    options: K,
    inner: Rect,
    strokes: Vec<Stroke>,
    bytes: usize,
}

struct Rasters<P, K> {
    entries: VecDeque<Entry<P, K>>,
    bytes: usize,
}

impl<P, K> Default for Rasters<P, K> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
        }
    }
}

pub(crate) fn render<P: Clone + Eq + 'static, K: Eq + 'static>(
    source: &str,
    parsed: Option<&P>,
    options: K,
    inner: Rect,
    buf: &mut Buffer,
    draw: impl FnOnce(&mut dyn Target),
) {
    let visible = inner.intersection(buf.area());
    if visible.is_empty() {
        return;
    }
    let Some(cache) = RenderCache::resource::<RefCell<Rasters<P, K>>>() else {
        return draw(buf);
    };
    // Layout is independent of clipping. A partially visible panel can
    // later expose a different part without needing to parse again.
    if inner.area() as usize > MAX_BYTES / size_of::<Stroke>() || source.len() > MAX_BYTES {
        #[cfg(feature = "cache-stats")]
        RenderCache::record(|stats| &mut stats.diagrams, false);
        return draw(buf);
    }
    for saved in cache.borrow().entries.iter().rev() {
        if saved.inner == inner
            && saved.options == options
            && saved.source.as_ref() == source
            && saved.parsed.as_ref() == parsed
        {
            #[cfg(feature = "cache-stats")]
            RenderCache::record(|stats| &mut stats.diagrams, true);
            return replay(&saved.strokes, buf);
        }
    }
    let mut strokes = Vec::new();
    draw(&mut strokes);
    #[cfg(feature = "cache-stats")]
    RenderCache::record(|stats| &mut stats.diagrams, false);
    replay(&strokes, buf);
    let bytes = strokes.capacity() * size_of::<Stroke>() + source.len() + size_of::<Entry<P, K>>();
    if bytes > MAX_BYTES {
        return;
    }
    let mut cache = cache.borrow_mut();
    while cache.entries.len() >= MAX_ENTRIES || cache.bytes + bytes > MAX_BYTES {
        let Some(old) = cache.entries.pop_front() else {
            break;
        };
        cache.bytes -= old.bytes;
    }
    cache.entries.push_back(Entry {
        source: source.into(),
        parsed: parsed.cloned(),
        options,
        inner,
        strokes,
        bytes,
    });
    cache.bytes += bytes;
}
