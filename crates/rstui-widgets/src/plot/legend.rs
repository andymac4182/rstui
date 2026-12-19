//! A selectable plot legend or floating grouped readout.
use rstui_core::{
    Buffer, KeyCode, KeyEvent, KeyEventKind, Modifier, Position, Rect, Style, Widget,
};

/// One series in a [`PlotLegend`]. Labels and values are borrowed.
#[derive(Debug, Clone, Copy)]
pub struct LegendItem<'a> {
    /// Application series key, stable across ordering changes.
    pub id: u64,
    /// Series label.
    pub label: &'a str,
    /// Value at the current or pinned timestamp.
    pub value: &'a str,
    /// Series marker.
    pub symbol: char,
    /// Style of the series marker.
    pub style: Style,
    /// Whether this series is visible on the plot.
    pub visible: bool,
}
impl<'a> LegendItem<'a> {
    /// A visible series with a solid dot.
    #[must_use]
    pub fn new(id: u64, label: &'a str, style: Style) -> Self {
        Self {
            id,
            label,
            value: "",
            symbol: '●',
            style,
            visible: true,
        }
    }
    /// Right-aligned value or comparison text.
    #[must_use]
    pub fn value(mut self, label: &'a str) -> Self {
        self.value = label;
        self
    }
    /// Use the marker from the corresponding plot layer.
    #[must_use]
    pub fn symbol(mut self, symbol: char) -> Self {
        self.symbol = symbol;
        self
    }
    /// Hidden series keep their position but use a muted marker.
    #[must_use]
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
}

/// Actions the reducer can apply to its series model.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum LegendAction {
    /// Move focus to a zero-based row in the current order.
    Focus(usize),
    /// Toggle the series with this ID.
    Toggle(u64),
    /// Show only the series with this ID.
    Isolate(u64),
}

/// Vertical series toggles with optional grouped values. Cost is bounded by
/// the visible rectangle even for long catalogs.
#[derive(Debug, Clone, Copy)]
pub struct PlotLegend<'a> {
    items: &'a [LegendItem<'a>],
    top: usize,
    focus: Option<usize>,
    style: Style,
    selected: Style,
    hidden: Style,
}
impl<'a> PlotLegend<'a> {
    /// Borrow the current series in display order.
    #[must_use]
    pub fn new(items: &'a [LegendItem<'a>]) -> Self {
        Self {
            items,
            top: 0,
            focus: None,
            style: Style::new(),
            selected: Style::new().add_modifier(Modifier::REVERSED),
            hidden: Style::new().add_modifier(Modifier::DIM),
        }
    }
    /// Choose the starting row and optional focused index. A valid focus
    /// is automatically revealed using the same layout as hit testing.
    #[must_use]
    pub fn window(mut self, top: usize, focus: Option<usize>) -> Self {
        self.top = top;
        self.focus = focus.filter(|&i| i < self.items.len());
        self
    }
    /// Base, selected and hidden row patches.
    #[must_use]
    pub fn styles(mut self, base: Style, selected: Style, hidden: Style) -> Self {
        self.style = base;
        self.selected = selected;
        self.hidden = hidden;
        self
    }
    /// First visible row after revealing focus.
    #[must_use]
    pub fn offset(&self, area: Rect) -> usize {
        let h = usize::from(area.height);
        let start = self.top.min(self.items.len().saturating_sub(h));
        self.focus
            .map_or(start, |i| start.min(i).max((i + 1).saturating_sub(h)))
    }
    /// Map a visible row to a series toggle.
    #[must_use]
    pub fn hit_test(&self, area: Rect, p: Position) -> Option<LegendAction> {
        if !area.contains(p) {
            return None;
        }
        let row = self.offset(area) + usize::from(p.y - area.y);
        Some(LegendAction::Toggle(self.items.get(row)?.id))
    }
    /// Use arrows, Home and End to focus, Space to toggle and Enter to
    /// isolate. Ignore key releases, modified events and repeated actions.
    #[must_use]
    pub fn key(&self, event: KeyEvent) -> Option<LegendAction> {
        if !event.modifiers.is_empty() || event.kind == KeyEventKind::Release {
            return None;
        }
        let last = self.items.len().checked_sub(1)?;
        let row = match event.code {
            KeyCode::Up => self.focus.map_or(last, |i| i.saturating_sub(1)),
            KeyCode::Down => self.focus.map_or(0, |i| (i + 1).min(last)),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Char(' ') if event.kind == KeyEventKind::Press => {
                return Some(LegendAction::Toggle(self.items[self.focus?].id));
            }
            KeyCode::Enter if event.kind == KeyEventKind::Press => {
                return Some(LegendAction::Isolate(self.items[self.focus?].id));
            }
            _ => return None,
        };
        Some(LegendAction::Focus(row))
    }

    /// Place a grouped readout beside the cursor, inside the plot bounds.
    /// Prefer the right side and flip left if needed. Returns an empty
    /// rectangle when there is no room without covering the anchor column.
    #[must_use]
    pub fn placement(&self, area: Rect, anchor: Position, width: u16) -> Rect {
        if !area.contains(anchor) || width == 0 || self.items.is_empty() {
            return Rect::ZERO;
        }
        let left = anchor.x - area.x;
        let right = area.right() - anchor.x - 1;
        let w = width.min(left.max(right));
        if w == 0 {
            return Rect::ZERO;
        }
        let h = self.items.len().min(usize::from(area.height)) as u16;
        let x = if w <= right {
            anchor.x + 1
        } else {
            anchor.x - w
        };
        let y = anchor.y.min(area.bottom() - h);
        Rect::new(x, y, w, h)
    }
}

impl Widget for PlotLegend<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.clear_region(area);
        buf.set_style(area, self.style);
        let start = self.offset(area);
        for (dy, item) in self.items[start..]
            .iter()
            .take(usize::from(area.height))
            .enumerate()
        {
            let y = area.y + dy as u16;
            let mut style = self.style;
            if !item.visible {
                style = style.patch(self.hidden);
            }
            if Some(start + dy) == self.focus {
                style = style.patch(self.selected);
            }
            buf.set_style(Rect::new(area.x, y, area.width, 1), style);
            let (symbol, ink) = if item.visible {
                (item.symbol, style.patch(item.style))
            } else {
                ('○', style)
            };
            buf.set_cell(Position::new(area.x, y), symbol, ink);
            if area.width <= 2 {
                continue;
            }
            let label = area.x + 2;
            let space = area.width - 2;
            let value_len = item.value.chars().take(usize::from(space)).count() as u16;
            // Keep room for a label and separator even if values are wide.
            let right = if value_len > 0 && value_len + 2 <= space {
                let x = area.right() - value_len;
                crate::stamp_label(buf, item.value, style, x, y, area.right());
                x - 1
            } else {
                area.right()
            };
            crate::stamp_label(buf, item.label, style, label, y, right);
        }
    }
}
