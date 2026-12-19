use super::{
    InspectorFields, InspectorLayout, InspectorPanel, InspectorRow, InspectorState, SourceLocation,
};
use rstui_core::{Buffer, Cell, Color, Constraint, Modifier, Position, Rect, Style, Widget};
use rstui_widgets::{SplitPane, Tabs};
use std::ops::Range;

/// Resolved identity and position in the current projection. Keep the key
/// for later work and resolve it again if the panel may have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InspectorSelection {
    /// Zero-based tab index.
    pub panel: usize,
    /// Current visible index in the panel.
    pub row: usize,
    /// Stable identifier from the panel.
    pub key: u64,
}

/// The control underneath a terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorHit {
    /// Visible tab, indexed in the full panel slice.
    Tab(usize),
    /// Visible summary.
    Row(InspectorSelection),
    /// Resize handle.
    Divider,
    /// Selected row's details.
    Details,
    /// Caller-provided source coordinates.
    Source(SourceLocation),
}

/// Full inspection view, rebuilt from borrowed panels each draw.
#[derive(Clone, Copy)]
pub struct Inspector<'a> {
    panels: &'a [&'a dyn InspectorPanel],
    state: &'a InspectorState,
    paused: bool,
    status: &'a str,
}

pub(super) struct Regions {
    pub tabs: Rect,
    pub body: Rect,
    pub rows: Rect,
    pub details: Rect,
    pub divider: Rect,
    pub footer: Rect,
    pub columns: bool,
    pub split: Option<SplitPane<'static>>,
}

impl<'a> Inspector<'a> {
    /// Borrow the panels and navigation state.
    #[must_use]
    pub fn new(panels: &'a [&'a dyn InspectorPanel], state: &'a InspectorState) -> Self {
        Self {
            panels,
            state,
            paused: false,
            status: "",
        }
    }
    /// Indicate that the application paused recording.
    #[must_use]
    pub fn paused(mut self, paused: bool) -> Self {
        self.paused = paused;
        self
    }
    /// Brief footer text such as a level, filter, or operation result.
    #[must_use]
    pub fn status(mut self, status: &'a str) -> Self {
        self.status = status;
        self
    }
    /// Tab shown after accounting for missing or removed panels.
    #[must_use]
    pub fn tab(self) -> Option<usize> {
        Some(
            self.state
                .settings
                .tab
                .min(self.panels.len().checked_sub(1)?),
        )
    }
    pub(super) fn active(self) -> Option<&'a dyn InspectorPanel> {
        Some(self.panels[self.tab()?])
    }
    fn at(self, row: usize) -> Option<InspectorSelection> {
        let panel = self.tab()?;
        let data = self.panels[panel];
        (row < data.len()).then(|| InspectorSelection {
            panel,
            row,
            key: data.key(row),
        })
    }
    /// Return the selected row. An evicted or filtered key yields no
    /// selection, so an action cannot target a replacement by accident.
    #[must_use]
    pub fn selection(self) -> Option<InspectorSelection> {
        let data = self.active()?;
        if let Some(key) = self.state.selected {
            if self.state.settings.tab == self.tab()? {
                let current = self.at(data.locate(key)?)?;
                return (current.key == key).then_some(current);
            }
        }
        self.at(if data.follow_tail() {
            data.len().checked_sub(1)?
        } else {
            0
        })
    }

    /// Source of the selected item, if explicitly provided.
    #[must_use]
    pub fn source(self) -> Option<SourceLocation> {
        self.active()?.source(self.selection()?.row)
    }

    pub(super) fn regions(self, area: Rect) -> Regions {
        let settings = self.state.settings;
        let columns = match settings.layout {
            InspectorLayout::Auto => area.width >= 68 || (area.height < 8 && area.width >= 16),
            InspectorLayout::Columns => true,
            InspectorLayout::Stacked => false,
        };
        let tabs = Rect::new(area.x, area.y, area.width, 1.min(area.height));
        let footer = if area.height >= 3 {
            Rect::new(area.x, area.bottom() - 1, area.width, 1)
        } else {
            Rect::ZERO
        };
        let body = Rect::new(
            area.x,
            tabs.bottom(),
            area.width,
            area.height.saturating_sub(tabs.height + footer.height),
        );
        let span = if columns { body.width } else { body.height };
        if !settings.details || span < 3 || body.is_empty() {
            return Regions {
                tabs,
                body,
                rows: body,
                divider: Rect::ZERO,
                details: Rect::ZERO,
                footer,
                columns,
                split: None,
            };
        }
        let length =
            (((u32::from(span) - 1) * u32::from(settings.split.clamp(10, 90)) + 50) / 100) as u16;
        let c = Constraint::Length(length.clamp(1, span - 2));
        let pane = (if columns {
            SplitPane::horizontal(c)
        } else {
            SplitPane::vertical(c)
        })
        .divider_style(Style::new().fg(Color::DarkGray));
        let (rows, details) = pane.split(body);
        let divider = pane.divider_rect(body);
        Regions {
            tabs,
            body,
            rows,
            details,
            divider,
            footer,
            columns,
            split: Some(pane),
        }
    }

    /// The list viewport, in the coordinates of the full projection.
    #[must_use]
    pub fn visible(self, area: Rect) -> Range<usize> {
        self.range(self.regions(area).rows.height)
    }

    fn range(self, h: u16) -> Range<usize> {
        let Some(data) = self.active() else {
            return 0..0;
        };
        let n = data.len();
        let height = usize::from(h).min(n);
        if height == 0 {
            return 0..0;
        }
        let mut start = self.state.first.min(n - height);
        if let Some(selection) = self.selection() {
            start = start.clamp(selection.row.saturating_sub(height - 1), selection.row);
        }
        start..start + height
    }

    // Ask only for titles near the active panel. A tab has two pads and a
    // separator even when its title is empty. The inline window covers up
    // to 256 adjacent tabs on very wide displays. Navigation uses full IDs.
    fn with_tabs<R>(self, width: u16, visit: impl FnOnce(usize, Tabs<'_>) -> R) -> Option<R> {
        let active = self.tab()?;
        let mut labels = [""; 256];
        let nearby = labels.len().min(usize::from(width) / 3 + 2);
        let first = active.saturating_sub(nearby - 1);
        let count = nearby.min(self.panels.len() - first);
        for (dest, panel) in labels[..count].iter_mut().zip(&self.panels[first..]) {
            *dest = panel.title();
        }
        let tabs = Tabs::segmented_labels(&labels[..count], active - first).highlight_style(
            Style::new()
                .bg(Color::Cyan)
                .fg(Color::Black)
                .add_modifier(Modifier::BOLD),
        );
        Some(visit(first, tabs))
    }

    /// Resolve a pointer against the same layout and visible rows used
    /// by the renderer.
    #[must_use]
    pub fn hit_test(self, area: Rect, point: Position) -> Option<InspectorHit> {
        let layout = self.regions(area);
        if layout.tabs.contains(point) {
            return self.with_tabs(area.width, |first, tabs| {
                tabs.tab_at(layout.tabs, point)
                    .map(|i| InspectorHit::Tab(first + i))
            })?;
        }
        if layout.divider.contains(point) {
            return Some(InspectorHit::Divider);
        }
        if layout.rows.contains(point) {
            let index = self
                .range(layout.rows.height)
                .nth(usize::from(point.y - layout.rows.y))?;
            return self.at(index).map(InspectorHit::Row);
        }
        if layout.details.contains(point) {
            if point.y == layout.details.y {
                if let Some(loc) = self.source() {
                    return Some(InspectorHit::Source(loc));
                }
            }
            return Some(InspectorHit::Details);
        }
        None
    }

    pub(super) fn field_height(self, area: Rect) -> u16 {
        area.height
            .saturating_sub(u16::from(self.source().is_some()))
    }

    pub(super) fn field_limit(self, area: Rect) -> usize {
        let Some(row) = self.selection() else {
            return 0;
        };
        let mut count = InspectorFields::counter();
        self.panels[row.panel].details(row.row, &mut count);
        count
            .len()
            .saturating_sub(usize::from(self.field_height(area)))
    }

    fn paint_details(self, mut area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let Some(selection) = self.selection() else {
            let msg = if self.state.selected.is_some() {
                "Hidden or expired. Home or End selects another row."
            } else {
                "No selection"
            };
            buf.set_str_clipped(
                area.position(),
                area.width,
                msg,
                Style::new().fg(Color::Yellow),
            );
            return;
        };
        let first = if self.state.detail == 0 {
            0
        } else {
            self.state.detail.min(self.field_limit(area))
        };
        if let Some(location) = self.source() {
            buf.set_fmt(
                area.position(),
                area.width,
                format_args!("{}:{}:{}", location.file, location.line, location.column),
                Style::new()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::UNDERLINED),
            );
            area.y += 1;
            area.height -= 1;
        }
        if !area.is_empty() {
            let mut fields = InspectorFields::new(buf, area, first);
            self.panels[selection.panel].details(selection.row, &mut fields);
        }
    }

    fn paint_status(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let base = Style::new().bg(Color::DarkGray);
        buf.set_style(area, base);
        let mut line = InspectorRow::new(buf, area, base);
        if self.paused {
            line.styled(Style::new().fg(Color::Yellow), " PAUSED ");
        }
        let position = self.selection().map_or(0, |s| s.row + 1);
        let total = self.active().map_or(0, |p| p.len());
        line.write(format_args!(" {position}/{total}  "));
        if !self.status.is_empty() {
            line.write(self.status);
            line.write("  ");
        }
        if self.state.detail_focus {
            line.write("Details  ↑↓ scroll  d list");
        } else {
            line.write("Tab panels  ↑↓ select  d fields  s split  End latest  o source");
        }
    }
}

impl Widget for Inspector<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        buf.fill_region(area, Cell::EMPTY);
        let Some(panel) = self.active() else {
            buf.set_str_clipped(
                area.position(),
                area.width,
                "No inspection panels",
                Style::new(),
            );
            return;
        };
        let layout = self.regions(area);
        self.with_tabs(area.width, |_, tabs| tabs.render(layout.tabs, buf));
        if let Some(split) = layout.split {
            split.render(layout.body, buf);
        }
        let selected = self.selection();
        let rows = layout.rows;
        if panel.is_empty() && !rows.is_empty() {
            buf.set_str_clipped(
                rows.position(),
                rows.width,
                "No matching rows",
                Style::new().fg(Color::DarkGray),
            );
        }
        for (n, index) in self.range(rows.height).enumerate() {
            let area = Rect::new(rows.x, rows.y + n as u16, rows.width, 1);
            let focused = selected.is_some_and(|s| s.row == index);
            let style = if focused {
                let color = if self.state.detail_focus {
                    Color::DarkGray
                } else {
                    Color::Blue
                };
                let ink = Style::new().bg(color).add_modifier(Modifier::BOLD);
                buf.set_style(area, ink);
                ink
            } else {
                Style::new()
            };
            let mut row = InspectorRow::new(buf, area, style);
            if area.width >= 3 {
                row.write(if focused { "› " } else { "  " });
            }
            panel.row(index, &mut row);
        }
        self.paint_details(layout.details, buf);
        self.paint_status(layout.footer, buf);
    }
}
