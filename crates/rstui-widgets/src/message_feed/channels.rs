use rstui_core::{Buffer, Color, InlineText, Modifier, Position, Rect, Span, Style, Widget};

/// Zero-copy row in a channel directory.
#[derive(Debug, Clone, Copy, Default)]
pub struct Channel<'a> {
    /// Label including any prefix, for example "# releases".
    pub name: &'a str,
    /// Unread posts. A zero count hides the number.
    pub unread: usize,
    /// Distinguish mentions from ordinary unread activity.
    pub mentioned: bool,
    /// Subdue notifications from a muted room.
    pub muted: bool,
}

/// Styles for [`ChannelList`].
#[derive(Debug, Clone, Copy)]
pub struct ChannelStyle {
    /// Read channels.
    pub normal: Style,
    /// Current channel. Layered over the label and badge.
    pub selected: Style,
    /// Muted channel.
    pub muted: Style,
    /// Unread channel.
    pub unread: Style,
    /// Mention indicator.
    pub mention: Style,
}

impl Default for ChannelStyle {
    fn default() -> Self {
        Self {
            normal: Style::new(),
            selected: Style::new().bg(Color::Blue).fg(Color::White),
            muted: Style::new().fg(Color::DarkGray),
            unread: Style::new().add_modifier(Modifier::BOLD),
            mention: Style::new()
                .fg(Color::LightRed)
                .add_modifier(Modifier::BOLD),
        }
    }
}

/// A single-line directory that requests only the displayed channels.
/// The source may project a filtered index or a [`ComboState`](crate::ComboState).
/// Maintain selection by stable key in the application when that order changes.
pub struct ChannelList<F> {
    len: usize,
    channel: F,
    offset: usize,
    selected: Option<usize>,
    style: ChannelStyle,
}

impl<'a, F: Fn(usize) -> Channel<'a>> ChannelList<F> {
    /// Read channels on demand by their displayed indices.
    #[must_use]
    pub fn new(len: usize, channel: F) -> Self {
        Self {
            len,
            channel,
            offset: 0,
            selected: None,
            style: ChannelStyle::default(),
        }
    }

    /// Scroll to a row, clamped to the last viewport.
    #[must_use]
    pub fn offset(mut self, index: usize) -> Self {
        self.offset = index;
        self
    }

    /// Highlight a displayed index.
    #[must_use]
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = Some(index);
        self
    }

    /// Customize the palette.
    #[must_use]
    pub fn style(mut self, style: ChannelStyle) -> Self {
        self.style = style;
        self
    }

    fn top(&self, area: Rect) -> usize {
        self.offset.min(self.len.saturating_sub(area.height.into()))
    }

    /// Resolve a displayed row without asking the source for a channel.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<usize> {
        if !area.contains(pos) {
            return None;
        }
        let index = self.top(area) + usize::from(pos.y - area.y);
        (index < self.len).then_some(index)
    }
}

impl<'a, F> Widget for ChannelList<F>
where
    F: Fn(usize) -> Channel<'a>,
{
    fn render(self, area: Rect, buf: &mut Buffer) {
        let clip = area.intersection(buf.area());
        if clip.is_empty() {
            return;
        }
        let top = self.top(area);
        for y in clip.y..clip.bottom() {
            let index = top + usize::from(y - area.y);
            if index >= self.len {
                break;
            }
            let channel = (self.channel)(index);
            let selected = self.selected == Some(index);
            let mut style = if channel.muted {
                self.style.muted
            } else if channel.unread > 0 || channel.mentioned {
                self.style.unread
            } else {
                self.style.normal
            };
            if selected {
                style = style.patch(self.style.selected);
            }
            let mut row = Rect::new(area.x, y, area.width, 1);
            buf.set_style(row, style);
            if channel.unread != 0 || channel.mentioned {
                let mark = if channel.mentioned { "@" } else { "" };
                let label = if channel.unread == 0 {
                    InlineText::<24>::new(format_args!("{mark}"))
                } else {
                    InlineText::<24>::new(format_args!("{mark}{}", channel.unread))
                };
                let width = label.as_str().len() as u16;
                if width < area.width {
                    let badge = Rect::new(area.right() - width, y, width, 1);
                    let color = if channel.mentioned && !selected {
                        style.patch(self.style.mention)
                    } else {
                        style
                    };
                    Span::styled(label.as_str(), color).render(badge, buf);
                    row.width -= width + 1;
                }
            }
            Span::styled(channel.name, style).render(row, buf);
        }
    }
}
