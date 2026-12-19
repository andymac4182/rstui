//! A bounded, wrapping timeline for channels, logs and conversations.
//!
//! Push application objects during update, then [prepare](FeedHistory::prepare)
//! once per batch at the content size. Measurement visits only exposed rows
//! and their neighbors. Painting and hit testing borrow that same layout.

mod channels;
pub use channels::{Channel, ChannelList, ChannelStyle};
#[cfg(test)]
mod tests;

use crate::{Paragraph, Wrap};
use rstui_core::{
    Buffer, Color, Modifier, Position, Rect, Reveal, ScrollState, Span, Style, VirtualAxis, Widget,
};
use std::collections::VecDeque;

/// Borrowed content for one entry. Keep message IDs and delivery state in
/// your own record and implement [`FeedEntry`] to expose it here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRow<'a> {
    /// An author or timestamp line above wrapped plain text. An empty
    /// heading omits that line, useful for consecutive posts by one author.
    Post {
        /// Display name and optional timestamp.
        heading: &'a str,
        /// Text to word wrap.
        text: &'a str,
    },
    /// A centered divider.
    Day(&'a str),
    /// First unread boundary, independent of the follow state.
    Unread(&'a str),
    /// Activatable history request.
    LoadOlder(&'a str),
    /// Non-interactive progress text.
    Loading(&'a str),
    /// Activatable failed fetch.
    Retry(&'a str),
}

/// Provide one zero-copy view of an application record.
pub trait FeedEntry {
    /// Project the record. Called during measurement and rendering.
    fn row(&self) -> MessageRow<'_>;
}

impl FeedEntry for MessageRow<'_> {
    fn row(&self) -> MessageRow<'_> {
        *self
    }
}

fn body(text: &str) -> Paragraph<'_> {
    Paragraph::plain(text).wrap(Wrap { trim: true })
}

impl MessageRow<'_> {
    fn height(self, width: u16) -> usize {
        match self {
            Self::Post { heading, text } => body(text)
                .line_count(width)
                .max(1)
                .saturating_add(usize::from(!heading.is_empty())),
            _ => 1,
        }
    }

    fn paint(self, mut rect: Rect, skipped: usize, style: FeedStyle, buf: &mut Buffer) {
        let (label, color) = match self {
            Self::Post { heading, text } => {
                let header = usize::from(!heading.is_empty());
                if header != 0 && skipped == 0 {
                    Span::styled(heading, style.heading)
                        .render(Rect::new(rect.x, rect.y, rect.width, 1), buf);
                    rect.y = rect.y.saturating_add(1);
                    rect.height -= 1;
                }
                if !rect.is_empty() {
                    body(text)
                        .style(style.body)
                        .scroll_rows(skipped.saturating_sub(header))
                        .render(rect, buf);
                }
                return;
            }
            Self::Day(text) | Self::Loading(text) => (text, style.divider),
            Self::Retry(text) => (text, style.error),
            Self::Unread(text) => (text, style.unread),
            Self::LoadOlder(text) => (text, style.action),
        };
        banner(rect, label, color, buf);
    }
}

fn banner(rect: Rect, label: &str, style: Style, buf: &mut Buffer) {
    Paragraph::plain(label)
        .style(style)
        .centered()
        .render(rect, buf);
}

struct Slot<T> {
    entry: T,
    measured_width: u16,
}

/// A fixed capacity timeline. Inserting at either end takes logarithmic
/// time with no storage growth. The other end is returned on eviction.
/// Heights outside the viewport remain estimates until needed.
pub struct FeedHistory<T> {
    slots: VecDeque<Slot<T>>,
    capacity: usize,
    axis: VirtualAxis,
    scroll: ScrollState,
    width: u16,
    height: u16,
    dirty: bool,
}

impl<T: FeedEntry> FeedHistory<T> {
    /// Reserve up to `capacity` entries and start following the tail.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            slots: VecDeque::with_capacity(capacity),
            capacity,
            axis: VirtualAxis::bounded(capacity),
            scroll: ScrollState::new(),
            width: 0,
            height: 0,
            dirty: false,
        }
    }

    /// Number of retained entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether there are no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Access the underlying record, including its application key.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&T> {
        self.slots.get(index).map(|s| &s.entry)
    }

    /// Mutate a record and mark its previous measurement as an estimate.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        let item = self.slots.get_mut(index)?;
        self.dirty = true;
        item.measured_width = 0;
        Some(&mut item.entry)
    }

    /// Whether newly appended entries come into view automatically.
    #[must_use]
    pub fn following(&self) -> bool {
        self.scroll.following()
    }

    /// Top content row, suitable for a scrollbar.
    #[must_use]
    pub fn offset(&self) -> usize {
        self.scroll.offset()
    }

    /// Estimated rows across all entries, including measured heights.
    #[must_use]
    pub fn total(&self) -> usize {
        self.axis.total()
    }

    /// Append an entry. When full, return the oldest entry. A zero limit
    /// immediately returns the incoming entry.
    pub fn push(&mut self, entry: T) -> Option<T> {
        if self.capacity == 0 {
            return Some(entry);
        }
        let evicted = if self.len() == self.capacity {
            let removed = self.axis.pop_front().expect("nonempty timeline");
            if !self.following() {
                self.scroll
                    .set_offset(self.offset().saturating_sub(removed));
            }
            self.slots.pop_front().map(|s| s.entry)
        } else {
            None
        };
        self.axis.push(1);
        self.slots.push_back(Slot {
            entry,
            measured_width: 0,
        });
        self.dirty = true;
        evicted
    }

    /// Add history immediately before the first entry. Insert a page in
    /// reverse order. Returns the newest entry when the window is full.
    pub fn prepend(&mut self, entry: T) -> Option<T> {
        if self.capacity == 0 {
            return Some(entry);
        }
        let evicted = if self.len() == self.capacity {
            self.axis.pop_back();
            self.slots.pop_back().map(|s| s.entry)
        } else {
            None
        };
        if !self.following() && !self.is_empty() {
            self.scroll.set_offset(self.offset().saturating_add(1));
        }
        self.axis.push_front(1);
        self.slots.push_front(Slot {
            entry,
            measured_width: 0,
        });
        self.dirty = true;
        evicted
    }

    /// Drop all history, retaining storage, and follow incoming entries.
    pub fn clear(&mut self) {
        self.slots.clear();
        while self.axis.pop_back().is_some() {}
        self.scroll = ScrollState::new();
        self.dirty = false;
    }

    /// Prepare for rendering at a content width and height, after updating
    /// any number of records. Returns the number of records measured.
    /// A resize reuses old heights as estimates and keeps the reader anchored.
    pub fn prepare(&mut self, width: u16, height: u16) -> usize {
        if !self.dirty && (self.width, self.height) == (width, height) {
            return 0;
        }
        self.width = width;
        self.height = height;
        self.dirty = false;
        if width == 0 || height == 0 {
            return 0;
        }
        let mut measured = 0;
        let extent = self.extent();
        let slots = &mut self.slots;
        self.axis
            .measure_window(&mut self.scroll, extent, 2, |index| {
                let item = &mut slots[index];
                if item.measured_width == width {
                    return None;
                }
                item.measured_width = width;
                measured += 1;
                Some(item.entry.row().height(width))
            });
        measured
    }

    fn extent(&self) -> usize {
        usize::from(self.height) - usize::from(!self.following() && self.height > 1)
    }

    fn refresh(&mut self) {
        self.dirty = true;
        self.prepare(self.width, self.height);
    }

    /// Scroll by wrapped lines. A positive movement to the end resumes
    /// following. When browsing, the last screen row offers a jump to latest.
    pub fn scroll_by(&mut self, delta: isize) {
        self.prepare(self.width, self.height);
        self.scroll
            .scroll_by(delta, self.total(), usize::from(self.height));
        self.refresh();
    }

    /// Keep the requested entry in view. Returns false for a missing index.
    pub fn reveal(&mut self, index: usize, align: Reveal) -> bool {
        self.prepare(self.width, self.height);
        if self.get(index).is_none() {
            return false;
        }
        self.scroll.set_offset(self.offset());
        // The first pass brings estimates into range. Then align precisely.
        for _ in 0..2 {
            if let Some(top) = self
                .axis
                .offset_for(index, align, self.offset(), self.extent())
            {
                self.scroll.set_offset(top);
                self.refresh();
            }
        }
        true
    }

    /// Resume following the newest post.
    pub fn latest(&mut self) {
        self.scroll
            .scroll_to_end(self.total(), usize::from(self.height));
        self.refresh();
    }
}

/// Feed palette. Styles apply on top of the containing pane.
#[derive(Debug, Clone, Copy)]
pub struct FeedStyle {
    /// Message content.
    pub body: Style,
    /// Author and timestamp.
    pub heading: Style,
    /// Day and loading labels.
    pub divider: Style,
    /// Unread boundary.
    pub unread: Style,
    /// Load history and jump-to-latest controls.
    pub action: Style,
    /// Failed fetch.
    pub error: Style,
}

impl Default for FeedStyle {
    fn default() -> Self {
        Self {
            body: Style::new(),
            heading: Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            divider: Style::new().fg(Color::DarkGray),
            unread: Style::new().fg(Color::Yellow),
            action: Style::new()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::UNDERLINED),
            error: Style::new().fg(Color::LightRed),
        }
    }
}

/// Pointer targets in the current history. Read the record with
/// [`FeedHistory::get`] before changing either end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedHit {
    /// Content or divider.
    Entry(usize),
    /// Ask the application for an older page.
    Older(usize),
    /// Retry a failed operation.
    Retry(usize),
    /// Resume live scrolling.
    Latest,
}

/// A virtual, variable-height timeline. Call [`FeedHistory::prepare`] when
/// the content area or records change, before borrowing them for the view.
pub struct MessageFeed<'a, T> {
    history: &'a FeedHistory<T>,
    style: FeedStyle,
    latest: &'a str,
}

impl<'a, T: FeedEntry> MessageFeed<'a, T> {
    /// Bind an already measured history.
    #[must_use]
    pub fn new(history: &'a FeedHistory<T>) -> Self {
        Self {
            history,
            style: FeedStyle::default(),
            latest: "↓ Jump to latest",
        }
    }

    /// Customize the palette.
    #[must_use]
    pub fn style(mut self, style: FeedStyle) -> Self {
        self.style = style;
        self
    }

    /// Customize the action offered to readers above the live tail.
    #[must_use]
    pub fn latest_label(mut self, label: &'a str) -> Self {
        self.latest = label;
        self
    }

    fn body_height(&self, area: Rect) -> u16 {
        area.height - u16::from(!self.history.following() && area.height > 1)
    }

    /// Resolve a pointer with the same clipping and offsets as rendering.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<FeedHit> {
        if !area.contains(pos) || self.history.is_empty() {
            return None;
        }
        let y = pos.y - area.y;
        if y >= self.body_height(area) {
            return Some(FeedHit::Latest);
        }
        let index = self
            .history
            .axis
            .item_at(self.history.offset().saturating_add(y.into()))?;
        Some(match self.history.get(index)?.row() {
            MessageRow::LoadOlder(_) => FeedHit::Older(index),
            MessageRow::Retry(_) => FeedHit::Retry(index),
            _ => FeedHit::Entry(index),
        })
    }
}

impl<T: FeedEntry> Widget for MessageFeed<'_, T> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() || self.history.is_empty() {
            return;
        }
        let height = self.body_height(area);
        let header = usize::from(clip.y - area.y);
        let extent = usize::from(height)
            .saturating_sub(header)
            .min(clip.height.into());
        let top = self.history.offset().saturating_add(header);
        for row in self.history.axis.visible(top, extent) {
            let rect = Rect::new(
                area.x,
                clip.y + row.offset as u16,
                area.width,
                row.visible as u16,
            );
            self.history.slots[row.index]
                .entry
                .row()
                .paint(rect, row.skipped, self.style, buf);
        }
        if height < area.height {
            banner(
                Rect::new(area.x, area.y + height, area.width, 1),
                self.latest,
                self.style.action,
                buf,
            );
        }
    }
}
