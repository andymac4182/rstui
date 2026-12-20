//! Caller-owned column order, visibility, pinning and interactive sizes.

use super::source::CellSource;
use rstui_core::VirtualAxis;
use std::{
    collections::{HashMap, HashSet},
    fmt,
};

/// Column placement relative to the scrollable middle group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pin {
    /// Keep at the left.
    Start,
    /// Scroll with the body.
    #[default]
    None,
    /// Keep at the right.
    End,
}

/// Schema and display settings for one column. A stable ID is independent
/// of the visible order. Column widths exclude the one-cell gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Stable column identity.
    pub id: u64,
    /// Header and menu label.
    pub label: String,
    width: u16,
    initial: u16,
    min: u16,
    max: u16,
    pin: Pin,
    visible: bool,
}

impl Column {
    /// Start visible, unpinned, at a width of at least one cell.
    #[must_use]
    pub fn new(id: u64, label: impl Into<String>, width: u16) -> Self {
        Self {
            id,
            label: label.into(),
            width: width.max(1),
            initial: width.max(1),
            min: 1,
            max: u16::MAX,
            pin: Pin::None,
            visible: true,
        }
    }
    /// Constrain resizing, including auto-fit.
    #[must_use]
    pub fn limits(mut self, min: u16, max: u16) -> Self {
        self.min = min.max(1);
        self.max = max.max(self.min);
        self.width = self.width.clamp(self.min, self.max);
        self
    }
    /// Set the initial edge group.
    #[must_use]
    pub fn pinned(mut self, pin: Pin) -> Self {
        self.pin = pin;
        self
    }
    /// Start visible or hidden.
    #[must_use]
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }
    /// Current width.
    #[must_use]
    pub fn width(&self) -> u16 {
        self.width
    }
    /// Current grouping.
    #[must_use]
    pub fn pin(&self) -> Pin {
        self.pin
    }
    /// Whether to display this column.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible
    }
}

/// Restorable user preferences for a column, independent of its label,
/// width limits and other schema details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnSetting {
    /// The schema ID.
    pub id: u64,
    /// User-selected width in cells.
    pub width: u16,
    /// Which edge stays fixed.
    pub pin: Pin,
    /// Whether to display the column.
    pub visible: bool,
}

impl From<&Column> for ColumnSetting {
    fn from(c: &Column) -> Self {
        Self {
            id: c.id,
            width: c.width,
            pin: c.pin,
            visible: c.visible,
        }
    }
}

/// Two schema entries specified the same column ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DuplicateColumn(pub u64);
impl fmt::Display for DuplicateColumn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "duplicate column ID {}", self.0)
    }
}
impl std::error::Error for DuplicateColumn {}

/// Order, pinning and width index shared by table painting, hit testing and
/// [`super::ColumnMenu`]. Change these in the reducer.
#[derive(Debug, Clone)]
pub struct Columns {
    items: Vec<Column>,
    order: Vec<usize>,
    ids: Vec<u64>,
    positions: HashMap<u64, usize>,
    pub(super) axis: VirtualAxis,
    pub(super) left: usize,
    pub(super) right: usize,
}

impl Columns {
    /// Validate unique IDs and calculate the first set of visible widths.
    pub fn new(columns: impl IntoIterator<Item = Column>) -> Result<Self, DuplicateColumn> {
        let items = columns.into_iter().collect::<Vec<_>>();
        let mut seen = HashSet::with_capacity(items.len());
        for col in &items {
            if !seen.insert(col.id) {
                return Err(DuplicateColumn(col.id));
            }
        }
        let mut out = Self {
            items,
            order: Vec::new(),
            ids: Vec::new(),
            positions: HashMap::new(),
            axis: VirtualAxis::uniform(0, 1).gap(1),
            left: 0,
            right: 0,
        };
        out.refresh();
        Ok(out)
    }
    fn refresh(&mut self) {
        self.order.clear();
        self.ids.clear();
        self.positions.clear();
        self.left = 0;
        self.right = 0;
        for group in [Pin::Start, Pin::None, Pin::End] {
            for (i, col) in self.items.iter().enumerate() {
                if col.pin == group && col.visible {
                    self.order.push(i);
                    self.positions.insert(col.id, self.ids.len());
                    self.ids.push(col.id);
                    self.left += usize::from(group == Pin::Start);
                    self.right += usize::from(group == Pin::End);
                }
            }
        }
        self.axis
            .replace_sizes(self.order.iter().map(|&i| usize::from(self.items[i].width)));
    }
    /// Restore saved order, widths, visibility and pins in a single
    /// rebuild. The first entry per known ID wins. Removed IDs are ignored,
    /// new columns follow in their original order, and widths respect the
    /// current schema limits. Reproject after a change to search columns.
    pub fn restore(&mut self, saved: impl IntoIterator<Item = ColumnSetting>) {
        let mut settings = HashMap::new();
        for (index, entry) in saved.into_iter().enumerate() {
            settings.entry(entry.id).or_insert((index, entry));
        }
        for column in &mut self.items {
            if let Some((_, setting)) = settings.get(&column.id) {
                column.width = setting.width.clamp(column.min, column.max);
                column.visible = setting.visible;
                column.pin = setting.pin;
            }
        }
        self.items
            .sort_by_key(|column| settings.get(&column.id).map_or(usize::MAX, |(i, _)| *i));
        self.refresh();
    }

    /// Source order, including hidden columns.
    #[must_use]
    pub fn all(&self) -> &[Column] {
        &self.items
    }
    /// Stable IDs in current display order.
    #[must_use]
    pub fn visible_ids(&self) -> &[u64] {
        &self.ids
    }
    /// Column at a visible index.
    #[must_use]
    pub fn at(&self, index: usize) -> Option<&Column> {
        self.items.get(*self.order.get(index)?)
    }
    /// Locate a visible column by ID.
    #[must_use]
    pub fn position(&self, id: u64) -> Option<usize> {
        self.positions.get(&id).copied()
    }
    fn get_mut(&mut self, id: u64) -> Option<&mut Column> {
        // A dragged divider belongs to a visible column. Avoid a full
        // schema scan for every report. Hidden columns have no rank.
        if let Some(i) = self.position(id) {
            return self.items.get_mut(self.order[i]);
        }
        self.items.iter_mut().find(|c| c.id == id)
    }
    /// Move to a new index in the full list. Pins retain their group.
    pub fn move_to(&mut self, id: u64, to: usize) -> bool {
        let Some(from) = self.items.iter().position(|c| c.id == id) else {
            return false;
        };
        let to = to.min(self.items.len() - 1);
        if from == to {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.refresh();
        true
    }
    /// Change pinning, preserving order within each group.
    pub fn pin(&mut self, id: u64, pin: Pin) -> bool {
        let Some(col) = self.get_mut(id) else {
            return false;
        };
        if col.pin == pin {
            return false;
        }
        col.pin = pin;
        self.refresh();
        true
    }
    /// Show or hide by stable identity.
    pub fn show(&mut self, id: u64, visible: bool) -> bool {
        let Some(col) = self.get_mut(id) else {
            return false;
        };
        if col.visible == visible {
            return false;
        }
        col.visible = visible;
        self.refresh();
        true
    }
    pub(super) fn drag(
        &self,
        id: u64,
        pos: rstui_core::Position,
        viewport: u16,
    ) -> Option<crate::ResizeDrag> {
        let col = self.at(self.position(id)?)?;
        Some(
            crate::ResizeDrag::edge(
                rstui_core::Direction::Horizontal,
                pos,
                col.width,
                col.max,
                col.pin() == Pin::End && self.axis.total() > usize::from(viewport),
            )
            .limits(col.min, col.max),
        )
    }

    /// Set an absolute width in cells. Returns whether it changed.
    pub fn resize(&mut self, id: u64, width: u16) -> bool {
        let Some(col) = self.get_mut(id) else {
            return false;
        };
        let width = width.clamp(col.min, col.max);
        if width == col.width {
            return false;
        }
        col.width = width;
        if let Some(index) = self.position(id) {
            self.axis.measure(index, usize::from(width));
        }
        true
    }
    /// Adjust by a signed keyboard or pointer delta.
    pub fn nudge(&mut self, id: u64, delta: i16) -> bool {
        let Some(c) = self.get_mut(id) else {
            return false;
        };
        let width = c.width.saturating_add_signed(delta);
        self.resize(id, width)
    }
    /// Return to the original width subject to current limits.
    pub fn reset_width(&mut self, id: u64) -> bool {
        let Some(c) = self.get_mut(id) else {
            return false;
        };
        let width = c.initial;
        self.resize(id, width)
    }
    /// Fit the header and a caller-selected sample of source rows.
    pub fn fit(
        &mut self,
        id: u64,
        source: &dyn CellSource,
        sample: impl IntoIterator<Item = usize>,
    ) -> bool {
        let Some(c) = self.get_mut(id) else {
            return false;
        };
        let mut width = c.label.chars().count();
        for row in sample {
            if width >= usize::from(c.max) {
                break;
            }
            if row < source.row_count() {
                width = width.max(source.cell(row, id).with_text(|s| s.chars().count()));
            }
        }
        self.resize(id, u16::try_from(width).unwrap_or(u16::MAX))
    }
}
