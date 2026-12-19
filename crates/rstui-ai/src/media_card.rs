//! Attachment metadata and progress, with a text alternative for terminals.
//! The app supplies the bytes, clocks, transcript and explicit capabilities.
//! This widget never opens a path, launches a player or fetches a URL.

use crate::action_row::{Actions, Button};
use rstui_core::{Buffer, Color, Modifier, Position, Rect, Style, Widget};
use rstui_widgets::Gauge;
use std::time::Duration;

/// Kind of attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// A still image, with optional alt text.
    Image,
    /// An audio clip or recording.
    Audio,
    /// A video clip.
    Video,
    /// A document or any other file.
    File,
}

impl MediaKind {
    /// Infer the kind from the MIME type alone. No file probing.
    #[must_use]
    pub fn from_mime(mime: &str) -> Self {
        let Some((kind, _)) = mime.trim().split_once('/') else {
            return Self::File;
        };
        if kind.eq_ignore_ascii_case("audio") {
            Self::Audio
        } else if kind.eq_ignore_ascii_case("video") {
            Self::Video
        } else if kind.eq_ignore_ascii_case("image") {
            Self::Image
        } else {
            Self::File
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::File => "File",
        }
    }
}

/// Current transfer state. Byte totals, when known, come from [`MediaCard::bytes`].
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTransfer<'a> {
    /// Waiting for the transfer to start.
    Queued,
    /// Bytes sent.
    Uploading(u64),
    /// Bytes received.
    Downloading(u64),
    /// Ready to use.
    #[default]
    Ready,
    /// Caller-supplied reason.
    Failed(&'a str),
}

/// Explicit user intent. Apply policy and resolve the media ID in the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    /// Cancel the active transfer.
    Cancel,
    /// Retry a failed transfer.
    Retry,
    /// Open the attachment.
    Open,
    /// Start or continue playback.
    Play,
    /// Pause playback.
    Pause,
}

impl Button for MediaAction {
    fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel",
            Self::Retry => "Retry",
            Self::Open => "Open",
            Self::Play => "Play",
            Self::Pause => "Pause",
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Text<'a> {
    Plain(&'a str),
    Indexed(&'a [&'a str]),
}

/// One row for name and actions, one for metadata, then an optional gauge
/// and a clipped transcript, caption or text alternative.
#[derive(Debug, Clone, Copy)]
pub struct MediaCard<'a> {
    name: &'a str,
    mime: &'a str,
    kind: MediaKind,
    transfer: MediaTransfer<'a>,
    bytes: Option<u64>,
    dimensions: Option<(u32, u32)>,
    duration: Option<Duration>,
    playback: Option<(Duration, bool)>,
    open: bool,
    text: Text<'a>,
    style: Style,
}

impl<'a> MediaCard<'a> {
    /// Start with metadata only. No file or playback action is enabled.
    pub fn new(name: &'a str, mime: &'a str) -> Self {
        Self {
            name,
            mime,
            kind: MediaKind::from_mime(mime),
            transfer: MediaTransfer::Ready,
            bytes: None,
            dimensions: None,
            duration: None,
            playback: None,
            open: false,
            text: Text::Plain(""),
            style: Style::new(),
        }
    }
    /// Set transfer status.
    #[must_use]
    pub fn transfer(mut self, transfer: MediaTransfer<'a>) -> Self {
        self.transfer = transfer;
        self
    }
    /// Known byte length. A zero total is treated as indeterminate for a live transfer.
    #[must_use]
    pub fn bytes(mut self, len: u64) -> Self {
        self.bytes = Some(len);
        self
    }
    /// Width and height in pixels.
    #[must_use]
    pub fn dimensions(mut self, width: u32, height: u32) -> Self {
        self.dimensions = Some((width, height));
        self
    }
    /// Playback length.
    #[must_use]
    pub fn duration(mut self, length: Duration) -> Self {
        self.duration = Some(length);
        self
    }
    /// Enable playback controls for ready audio and video. No audio is emitted.
    #[must_use]
    pub fn playback(mut self, position: Duration, playing: bool) -> Self {
        self.playback = Some((position, playing));
        self
    }
    /// Enable the Open action for ready files.
    #[must_use]
    pub fn allow_open(mut self, enabled: bool) -> Self {
        self.open = enabled;
        self
    }
    /// Display a borrowed multiline transcript or alt text. Long lines clip.
    #[must_use]
    pub fn transcript(mut self, content: &'a str) -> Self {
        self.text = Text::Plain(content);
        self
    }
    /// Display pre-split lines starting at a scroll offset without scanning previous lines.
    #[must_use]
    pub fn transcript_lines(mut self, lines: &'a [&'a str], offset: usize) -> Self {
        self.text = Text::Indexed(lines.get(offset..).unwrap_or_default());
        self
    }
    /// Base style.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    fn player(&self) -> Option<(Duration, bool)> {
        if self.transfer != MediaTransfer::Ready
            || !matches!(self.kind, MediaKind::Audio | MediaKind::Video)
        {
            return None;
        }
        self.playback
            .map(|(at, playing)| (self.duration.map_or(at, |total| at.min(total)), playing))
    }

    /// Available actions, highest priority first.
    #[must_use]
    pub fn actions(&self) -> [Option<MediaAction>; 2] {
        use MediaAction::{Cancel, Open, Pause, Play, Retry};
        match self.transfer {
            MediaTransfer::Queued | MediaTransfer::Uploading(_) | MediaTransfer::Downloading(_) => {
                [Some(Cancel), None]
            }
            MediaTransfer::Ready => [
                self.player()
                    .map(|(_, playing)| if playing { Pause } else { Play }),
                self.open.then_some(Open),
            ],
            MediaTransfer::Failed(_) => [Some(Retry), None],
        }
    }

    /// Resolve a click on a whole visible action.
    #[must_use]
    pub fn intent_at(&self, point: Position, area: Rect) -> Option<MediaAction> {
        Actions::new(area, self.actions()).at(point)
    }

    /// Transfer or playback progress as a fraction, clipped to the known length.
    #[must_use]
    pub fn progress(&self) -> Option<f64> {
        match self.transfer {
            MediaTransfer::Uploading(done) | MediaTransfer::Downloading(done) => {
                let total = self.bytes.filter(|&n| n > 0)?;
                Some(done.min(total) as f64 / total as f64)
            }
            MediaTransfer::Ready => {
                let (at, _) = self.player()?;
                let total = self.duration.filter(|d| !d.is_zero())?;
                Some(at.as_secs_f64() / total.as_secs_f64())
            }
            _ => None,
        }
    }

    fn metadata(&self, row: Rect, buf: &mut Buffer) {
        let mut at = row.position();
        let mut draw = |args: std::fmt::Arguments<'_>, style| {
            at = buf.set_fmt(at, row.right().saturating_sub(at.x), args, style);
        };
        match self.transfer {
            MediaTransfer::Failed(reason) => {
                draw(format_args!("Failed · {reason}"), self.style.fg(Color::Red))
            }
            MediaTransfer::Queued => draw(format_args!("Queued"), self.style.fg(Color::Yellow)),
            MediaTransfer::Uploading(n) | MediaTransfer::Downloading(n) => {
                let label = if matches!(self.transfer, MediaTransfer::Uploading(_)) {
                    "Uploading"
                } else {
                    "Downloading"
                };
                if let Some(total) = self.bytes.filter(|&n| n > 0) {
                    draw(
                        format_args!("{label} · {} / {total} bytes", n.min(total)),
                        self.style,
                    );
                } else {
                    draw(format_args!("{label} · {n} bytes"), self.style);
                }
            }
            MediaTransfer::Ready => {
                if let Some((pos, playing)) = self.player() {
                    let s = pos.as_secs();
                    let label = if playing { "Playing" } else { "Paused" };
                    draw(
                        format_args!("{label} · {}:{:02} / ", s / 60, s % 60),
                        self.style,
                    );
                }
                if let Some(duration) = self.duration {
                    let s = duration.as_secs();
                    draw(format_args!("{}:{:02} · ", s / 60, s % 60), self.style);
                } else if self.player().is_some() {
                    draw(format_args!("? · "), self.style);
                }
                if let Some((w, h)) = self.dimensions {
                    draw(format_args!("{w}×{h} · "), self.style);
                }
                if let Some(n) = self.bytes {
                    draw(format_args!("{n} bytes · "), self.style);
                }
                draw(format_args!("{}", self.mime), self.style);
            }
        }
    }
}

impl Widget for MediaCard<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let actions = Actions::new(area, self.actions());
        let body = actions.body;
        buf.set_style(area, self.style);
        buf.set_fmt(
            body.position(),
            body.width,
            format_args!("{} · {}", self.kind.label(), self.name),
            self.style.add_modifier(Modifier::BOLD),
        );
        actions.paint(buf, self.style);
        let mut rows = area.y.saturating_add(1)..area.bottom();
        let Some(y) = rows.next() else {
            return;
        };
        self.metadata(Rect::new(area.x, y, area.width, 1), buf);
        if let Some(progress) = self.progress() {
            let Some(y) = rows.next() else {
                return;
            };
            Gauge::default()
                .ratio(progress)
                .gauge_style(self.style.fg(Color::Cyan))
                .render(Rect::new(area.x, y, area.width, 1), buf);
        }
        let mut line = |y, text: &str| {
            buf.set_fmt(
                Position::new(area.x, y),
                area.width,
                format_args!("{text}"),
                self.style,
            );
        };
        match self.text {
            Text::Plain(text) => {
                for (y, s) in rows.zip(text.lines()) {
                    line(y, s);
                }
            }
            Text::Indexed(lines) => {
                for (y, s) in rows.zip(lines) {
                    line(y, s);
                }
            }
        }
    }
}
